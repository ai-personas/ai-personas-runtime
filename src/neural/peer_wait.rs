//! Voluntary waits for a peer's change of continuation or a peer's public
//! issue in this activity. Neither assigns work nor changes the peer's state.
use super::{
    context::Snapshot,
    failure,
    protocol::{Continuation, Operation, Participation, PeerPublication, PublicationKind},
    store, Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Check whether an event `(kind, target)` emitted in this activity will actually
/// wake a waiting peer under `store::wait_signal` / `store::matching_event`.
/// Only checks inbox wake conditions (direct peer knock, `on_events`, or completely
/// unfiltered wait); `on_peer_publication` and `on_peer_settled` are checked separately.
pub(super) fn wait_matches_inbox_event(
    continuation: &Value,
    peer: &str,
    kind: &str,
    target: &str,
    from_peer: bool,
) -> bool {
    if target != peer && target != "*" {
        return false;
    }
    if continuation["kind"].as_str().is_some_and(|k| k != "wait") {
        return false;
    }
    // Mirrors store::wait_signal: a direct peer knock addressed specifically to a waiting
    // peer always wakes their voluntary Wait (never Continuation::Stop), even when on_events
    // only listed ["user_message"] or they are waiting on peer settlement/publication.
    // Broadcast target="*" remains governed by on_events below.
    if from_peer
        && target == peer
        && matches!(
            kind,
            "message" | "handoff_offered" | "contribution_proposal" | "agreement_proposed"
        )
    {
        return true;
    }
    let on_events = continuation["on_events"].as_array();
    let on_peer_settled = continuation["on_peer_settled"].as_array();
    let on_peer_publication = continuation["on_peer_publication"].as_array();
    let has_events = on_events.is_some_and(|a| !a.is_empty());
    let has_settled = on_peer_settled.is_some_and(|a| !a.is_empty());
    let has_publication = on_peer_publication.is_some_and(|a| !a.is_empty());
    // Mirrors store::wait_signal: only a completely unfiltered wait defaults to any inbox arrival.
    let check_inbox = has_events || (!has_settled && !has_publication);
    if !check_inbox {
        return false;
    }
    if !has_events {
        return kind != "appraisal_selected";
    }
    let target_matches_peer = target == peer
        || (target == "*"
            && matches!(
                kind,
                "message" | "handoff_resolved" | "agreement_proposed" | "agreement_response"
            ));
    let incoming_peer_message = from_peer
        && target_matches_peer
        && matches!(
            kind,
            "message"
                | "reply"
                | "handoff_offered"
                | "handoff_resolved"
                | "contribution_proposal"
                | "agreement_proposed"
                | "agreement_response"
                | "asset_feedback"
                | "request_reply"
                | "request_delivery"
                | "requester_message"
                | "requester_review"
                | "request_declined"
                | "request_left"
        );
    let status = matches!(kind, "request_joined" | "request_declined" | "request_left");
    let returned = matches!(
        kind,
        "request_reply" | "request_delivery" | "request_declined" | "request_left"
    );
    on_events
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|requested| {
            requested == kind
                || (requested == "peer_message" && incoming_peer_message)
                || (requested == "result_review" && kind == "package_review")
                || (matches!(requested, "delivery" | "result_delivery")
                    && matches!(kind, "delivery" | "request_delivery"))
                || (requested == "request_status" && status)
                || (requested == "request_return" && returned)
        })
}

fn wait_matches_publication(continuation: &Value, actor: &str, pub_kind: &str) -> bool {
    continuation["on_peer_publication"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|watch| watch["peer"] == actor && watch["kind"] == pub_kind)
}

fn peer_watches_actor_settlement(
    continuation: &Value,
    work: &str,
    actor: &str,
    actor_revision: i64,
) -> bool {
    let prefix = format!("participation:{work}/{actor}@");
    continuation["on_peer_settled"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|basis| {
            basis
                .strip_prefix(&prefix)
                .and_then(|rev| rev.parse::<i64>().ok())
                .is_some_and(|rev| rev > 0 && rev <= actor_revision)
        })
}

fn has_active_inference_or_outbox(exec: &Value, work: &str) -> bool {
    exec["inference"].as_array().is_some_and(|a| {
        a.iter()
            .any(|item| item["work"].as_str().is_none_or(|w| w == work))
    }) || exec["unfinished_effects"].as_array().is_some_and(|a| {
        a.iter().any(|item| {
            item["work"].as_str().is_none_or(|w| w == work) && item["state"] != "uncertain"
        })
    })
}

fn has_active_execution(exec: &Value, work: &str, peer: &str, continuation: &Value) -> bool {
    exec["inference"].as_array().is_some_and(|a| {
        a.iter()
            .any(|item| item["work"].as_str().is_none_or(|w| w == work))
    }) || (wait_matches_inbox_event(continuation, peer, "tool_result", peer, false)
        && exec["unfinished_effects"].as_array().is_some_and(|a| {
            a.iter().any(|item| {
                item["work"].as_str().is_none_or(|w| w == work) && item["state"] != "uncertain"
            })
        }))
        || exec["background_jobs"].as_array().is_some_and(|a| {
            a.iter().any(|item| {
                item["work"].as_str().is_none_or(|w| w == work) && item["state"] != "uncertain"
            })
        })
}

/// True when `op` mutates shared/workspace/persona state or emits a peer-visible
/// effect, rather than being a pure read-only query (`tools.search`, `asset.list`,
/// `work.outcomes`, `experience.search`, etc.).
pub(super) fn is_mutating_or_peer_visible_op(op: &Operation) -> bool {
    matches!(
        op.tool.as_str(),
        "asset.save"
            | "asset.register"
            | "asset.organize"
            | "asset.feedback"
            | "asset.import"
            | "workspace.write"
            | "workspace.edit"
            | "workspace.bundle"
            | "peer.message"
            | "peer.invite"
            | "peer.respond"
            | "work.commitment"
            | "work.propose_agreement"
            | "work.agreement_position"
            | "work.leave"
            | "work.assume"
            | "work.handoff"
            | "work.outcome"
            | "work.request"
            | "work.respond"
            | "result.review"
            | "result.deliver"
            | "human.request"
            | "human.issue_packet"
            | "human.withdraw"
            | "persona.create"
            | "persona.initialize"
            | "persona.patch"
            | "persona.assess"
            | "development.update"
            | "development.close"
            | "relationship.record"
            | "relationship.retire"
            | "command.local"
            | "command.run"
            | "command.install"
            | "geometry.install"
            | "geometry.render"
            | "document.print_html"
            | "compute.run"
    )
}

fn asset_feedback_recipient(db: &Connection, op: &Operation) -> Option<String> {
    if let Some(parent_ref) = op.input["reply_to"].as_str() {
        let report = store::exact(db, parent_ref).ok()?;
        if report.reference.kind == "asset_feedback"
            && report.body["author_kind"].as_str() != Some("operator")
        {
            return report.body["author"].as_str().map(str::to_owned);
        }
        return None;
    }
    let asset_ref = op.input["reference"].as_str()?;
    let asset = store::exact(db, asset_ref).ok()?;
    if asset.reference.kind != "asset" {
        return None;
    }
    asset.body["last_content_author"]
        .as_str()
        .or_else(|| asset.body["owner"].as_str())
        .map(str::to_owned)
}

pub(super) fn op_event_for_peer(
    db: &Connection,
    op: &Operation,
    peer: &str,
) -> Option<(&'static str, String, Option<&'static str>)> {
    match op.tool.as_str() {
        "peer.message" => match op.input["to"].as_str() {
            Some(to) if to == peer || to == "*" => Some(("message", to.to_owned(), None)),
            _ => None,
        },
        "work.handoff" => match op.input["kind"].as_str() {
            Some("offer") if op.input["to"].as_str() == Some(peer) => {
                Some(("handoff_offered", peer.to_owned(), None))
            }
            Some("answer" | "withdraw") => Some(("handoff_resolved", "*".to_owned(), None)),
            _ => None,
        },
        "work.propose_agreement" => Some(("agreement_proposed", "*".to_owned(), None)),
        "work.agreement_position" => Some(("agreement_response", "*".to_owned(), None)),
        "peer.invite" if op.input["persona"].as_str() == Some(peer) => {
            Some(("contribution_proposal", peer.to_owned(), None))
        }
        "result.deliver" => Some(("delivery", "*".to_owned(), Some("delivery"))),
        "result.review" => Some(("package_review", "*".to_owned(), Some("package_review"))),
        "work.outcome" => Some(("outcome_changed", "*".to_owned(), None)),
        "work.commitment" => Some(("commitment_changed", "*".to_owned(), None)),
        "work.assume" => Some(("responsibility_accepted", "*".to_owned(), None)),
        "asset.feedback"
            if asset_feedback_recipient(db, op).as_deref() == Some(peer) =>
        {
            Some(("asset_feedback", peer.to_owned(), None))
        }
        "peer.respond" if op.input["accept"] == true => {
            Some(("invitation_response", "*".to_owned(), None))
        }
        _ => None,
    }
}

fn wakes_peer(
    db: &Connection,
    ops: &[Operation],
    snapshot: &Snapshot,
    peer: &str,
    continuation: &Value,
) -> bool {
    if ops.is_empty() {
        return false;
    }
    // Adopting this Wait decision settles `actor` at a newer revision and wakes any peer
    // watching `actor` via `on_peer_settled`, provided this decision performs at least one
    // state-mutating or peer-visible operation (not pure read-only queries like tools.search,
    // asset.list, work.outcomes, or experience.search).
    if ops.iter().any(is_mutating_or_peer_visible_op)
        && peer_watches_actor_settlement(
            continuation,
            &snapshot.work,
            &snapshot.actor,
            snapshot.participation_revision,
        )
    {
        return true;
    }
    ops.iter().any(|op| {
        let Some((kind, target, pub_kind)) = op_event_for_peer(db, op, peer) else {
            return false;
        };
        wait_matches_inbox_event(continuation, peer, kind, &target, true)
            || pub_kind.is_some_and(|pk| wait_matches_publication(continuation, &snapshot.actor, pk))
    })
}

/// Bind choices to the roster in the input, not the roster at adoption.
/// A settlement follows a specific ready, explicitly resumed, or actively
/// executing / same-turn woken waiting edition. A publication follows an issuer,
/// whose next public notice need not come from that edition.
pub(super) fn validate_with_ops(
    db: &Connection,
    snapshot: &Snapshot,
    triggers: &[String],
    publications: &[PeerPublication],
    ops: &[Operation],
) -> Result<()> {
    let peers = || {
        snapshot.data["participants"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| {
                snapshot.model.is_some()
                    && p["persona"]
                        .as_str()
                        .is_some_and(|who| !who.is_empty() && who != snapshot.actor)
                    && p["accepted"] == true
                    && p["declined"] == false
                    && p["departure"].is_null()
                    && p["closed_by_activity"].is_null()
            })
    };
    for basis in triggers {
        if !peers().any(|p| {
            let Some(peer) = p["persona"].as_str() else {
                return false;
            };
            p["reference"] == *basis
                && p["execution"]["persona_control"]["state"] != "paused"
                && (p["continuation"]["kind"] == "ready"
                    || p["resume_requested"] == true
                    || (p["continuation"]["kind"] == "wait"
                        && (has_active_execution(
                            &p["execution"],
                            &snapshot.work,
                            peer,
                            &p["continuation"],
                        ) || wakes_peer(db, ops, snapshot, peer, &p["continuation"]))))
        }) {
            return Err(failure("Use the exact participation reference of a non-paused accepted peer who is ready, has resume_requested=true, or is waiting with active execution in this activity or a state-mutating/peer-visible operation in this decision that actually matches that peer's wait filters (on_events / on_peer_publication / on_peer_settled). An unresumed stopped or paused peer, or a waiting peer whose wait filter will not wake on your operations, has not undertaken another decision."));
        }
    }
    for publication in publications {
        let viable = peers().any(|p| {
            p["persona"] == publication.peer
                && p["execution"]["persona_control"]["state"] != "paused"
                && (p["continuation"]["kind"] != "stop"
                    || p["resume_requested"] == true
                    || has_active_inference_or_outbox(&p["execution"], &snapshot.work))
        }) || ops.iter().any(|op| {
            op.tool == "peer.invite" && op.input["persona"] == publication.peer
        });
        if !viable {
            return Err(failure("For on_peer_publication, name a non-paused accepted peer from this activity who is ready, waiting, has resume_requested=true, or has active execution (or invite them in this decision). A publication watch does not resume an unresumed stopped or paused peer."));
        }
    }
    Ok(())
}

// A public notice names an exact edition written by the same decision. Check
// that binding without requiring an addressed copy, a current head, or files.
fn matches_issue(
    db: &Connection,
    watch: &PeerPublication,
    work: &str,
    call: &str,
    digest: &str,
) -> Result<bool> {
    let notice: Value = store::object(db, digest)?;
    let Some(reference) = notice["reference"].as_str() else {
        return Ok(false);
    };
    if !reference
        .split_once(':')
        .is_some_and(|(kind, _)| kind == watch.kind.event())
    {
        return Ok(false);
    }
    let issue = store::exact(db, reference)?;
    if issue.reference.handle() != reference
        || issue.body["work"] != work
        || !store::written_by(db, &issue, call)?
    {
        return Ok(false);
    }
    let b = &issue.body;
    let own = match watch.kind {
        PublicationKind::Delivery => b["owner"] == watch.peer,
        PublicationKind::PackageReview => {
            b["author"] == watch.peer
                && b["author_kind"] == "persona"
                && b["decision"] == call
                && b["reference"] == reference
        }
    };
    Ok(own && notice == watch.kind.notice(reference, b))
}

/// Match the unread public notice, not the current delivery library, a private
/// copy, or a promise in a message. Use the chooser's inbox cursor, so issues
/// committed while it was thinking are neither missed nor consumed here.
pub(super) fn publication_event(
    db: &Connection,
    part: &Participation,
    publications: &[PeerPublication],
) -> Result<Option<i64>> {
    if publications.is_empty() {
        return Ok(None);
    }
    let mut query = db.prepare_cached(
        "SELECT e.digest,i.id,e.seq FROM events e JOIN invocations i ON i.id=e.invocation
        WHERE e.work=?1 AND e.seq>?2 AND e.actor=?3 AND e.kind=?4 AND e.target='*'
          AND i.work=e.work AND i.actor=e.actor AND i.state='accepted'
          AND EXISTS(SELECT 1 FROM events j WHERE j.work=e.work AND j.target=?5
                     AND j.kind='invitation' AND j.seq<=e.seq)
          AND NOT EXISTS(SELECT 1 FROM events old WHERE old.work=e.work AND old.target='*'
                     AND old.seq<e.seq AND old.kind=e.kind AND old.digest=e.digest
                     AND old.actor=e.actor AND old.invocation=e.invocation)",
    )?;
    for trigger in publications {
        if trigger.peer == part.persona {
            continue;
        }
        let mut rows = query.query(params![
            part.work,
            part.cursor,
            trigger.peer,
            trigger.kind.event(),
            part.persona
        ])?;
        while let Some(row) = rows.next()? {
            // A broken pointer is not evidence of a peer issue. Keep looking:
            // it needn't mask an intact notice or a different chosen condition.
            if matches_issue(
                db,
                trigger,
                &part.work,
                row.get_ref(1)?.as_str()?,
                row.get_ref(0)?.as_str()?,
            )
            .unwrap_or(false)
            {
                return Ok(Some(row.get(2)?));
            }
        }
    }
    Ok(None)
}

/// Wake a peer-publication wait cleanly if any watched peer has moved to stop,
/// departed, declined, or been closed at a participation revision strictly newer
/// than this wait's basis.
pub(super) fn publication_peer_stopped_ref(
    db: &Connection,
    part: &Participation,
) -> Result<Option<String>> {
    let Continuation::Wait {
        on_peer_publication, ..
    } = &part.continuation
    else {
        return Ok(None);
    };
    if on_peer_publication.is_empty() {
        return Ok(None);
    }
    let self_id = format!("{}/{}", part.work, part.persona);
    let wait_origin: Option<(i64, String)> = db
        .query_row(
            "SELECT v.rowid, i.snapshot FROM versions v JOIN invocations i ON i.id = v.invocation
             WHERE v.kind = 'participation' AND v.id = ?1 AND i.work = ?2 AND i.actor = ?3 AND i.state = 'accepted'
             ORDER BY v.revision DESC LIMIT 1",
            params![self_id, part.work, part.persona],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (wait_rowid, snapshot_participants) = match wait_origin {
        Some((rowid, digest)) => {
            let participants = store::object::<Value>(db, &digest)
                .ok()
                .map(|snap| snap["data"]["participants"].clone());
            (Some(rowid), participants)
        }
        None => {
            let rowid: Option<i64> = db
                .query_row(
                    "SELECT rowid FROM versions WHERE kind = 'participation' AND id = ?1 ORDER BY revision DESC LIMIT 1",
                    [&self_id],
                    |r| r.get(0),
                )
                .optional()?;
            (rowid, None)
        }
    };
    let mut watched_peers = BTreeSet::new();
    for watch in on_peer_publication {
        if watch.peer != part.persona {
            watched_peers.insert(watch.peer.as_str());
        }
    }
    for peer in watched_peers {
        let peer_id = format!("{}/{peer}", part.work);
        let Some(head) = store::head(db, "participation", &peer_id)? else {
            continue;
        };
        let peer_paused = store::stopped(db, &part.work, peer)?.is_some();
        let stopped = peer_paused
            || (head.body["continuation"]["kind"] == "stop"
                && head.body["pending_resume"].is_null())
            || !head.body["departure"].is_null()
            || head.body["declined"] == true
            || !head.body["closed_by_activity"].is_null();
        if !stopped {
            continue;
        }
        let basis_rev: Option<i64> = snapshot_participants
            .as_ref()
            .and_then(|arr| arr.as_array())
            .and_then(|arr| arr.iter().find(|p| p["persona"] == peer))
            .and_then(|p| p["reference"].as_str())
            .and_then(|r| r.rsplit_once('@'))
            .and_then(|(_, rev)| rev.parse::<i64>().ok());
        let newer = if peer_paused {
            true
        } else if let Some(basis) = basis_rev {
            head.reference.revision > basis
        } else if let Some(w_rowid) = wait_rowid {
            let peer_rowid: Option<i64> = db
                .query_row(
                    "SELECT rowid FROM versions WHERE kind = 'participation' AND id = ?1 AND revision = ?2",
                    params![peer_id, head.reference.revision],
                    |r| r.get(0),
                )
                .optional()?;
            peer_rowid.is_some_and(|r| r > w_rowid)
        } else {
            false
        };
        if newer {
            return Ok(Some(head.reference.handle()));
        }
    }
    Ok(None)
}

/// Read the first subsequent wait/stop that this peer actually chose. The
/// history matters: it may have woken again before the follower's next call.
/// Expose no private inbox, working note, tool result or pending resume reason.
pub(super) fn changes(db: &Connection, part: &Participation) -> Result<Vec<Value>> {
    let Continuation::Wait {
        on_peer_settled, ..
    } = &part.continuation
    else {
        return Ok(vec![]);
    };
    let mut rows = Vec::new();
    for trigger in on_peer_settled.iter().collect::<BTreeSet<_>>() {
        let basis = store::exact(db, trigger)?;
        let peer = basis.body["persona"]
            .as_str()
            .ok_or_else(|| failure("Missing followed peer"))?;
        if basis.reference.kind != "participation"
            || basis.reference.handle() != *trigger
            || basis.reference.id != format!("{}/{peer}", part.work)
            || basis.body["work"] != part.work
            || peer == part.persona
            || basis.body["accepted"] != true
            || basis.body["declined"] != false
            || !basis.body["departure"].is_null()
            || !basis.body["closed_by_activity"].is_null()
            || (!matches!(
                basis.body["continuation"]["kind"].as_str(),
                Some("ready" | "wait")
            ) && !basis.body["pending_resume"].is_object())
        {
            return Err(failure(
                "Invalid ready, waiting, or explicitly resumed participation for the selected peer wake",
            ));
        }
        let next: Option<(i64, String)> = db.query_row(
            "SELECT v.revision,v.digest FROM versions v JOIN invocations i ON i.id=v.invocation
             JOIN objects o ON o.digest=v.digest WHERE v.kind='participation' AND v.id=?1 AND v.revision>?2
             AND i.work=?3 AND i.actor=?4 AND i.state='accepted'
             AND json_extract(CAST(o.bytes AS TEXT),'$.pending_resume') IS NULL
             AND json_extract(CAST(o.bytes AS TEXT),'$.continuation.kind') IN ('wait','stop')
             ORDER BY v.revision LIMIT 1", params![basis.reference.id, basis.reference.revision, part.work, peer],
             |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        if let Some((revision, digest)) = next {
            let b: Value = store::object(db, &digest)?;
            if b["work"] != part.work
                || b["persona"] != peer
                || !matches!(b["continuation"]["kind"].as_str(), Some("wait" | "stop"))
            {
                return Err(failure(
                    "The followed choice does not match its participation",
                ));
            }
            rows.push(json!({"peer":peer,"after":trigger,"choice_edition":format!("participation:{}@{revision}",basis.reference.id),"choice":b["continuation"]["kind"]}));
        } else if store::stopped(db, &part.work, peer)?.is_some() {
            let head_ref = store::head(db, "participation", &basis.reference.id)?
                .map(|r| r.reference.handle())
                .unwrap_or_else(|| trigger.clone());
            rows.push(json!({"peer":peer,"after":trigger,"choice_edition":head_ref,"choice":"paused"}));
        }
    }
    Ok(rows)
}
