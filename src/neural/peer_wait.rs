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

fn has_active_execution(exec: &Value) -> bool {
    exec["inference"].as_array().is_some_and(|a| !a.is_empty())
        || exec["unfinished_effects"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
        || exec["background_jobs"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
}

fn wakes_peer(ops: &[Operation], peer: &str) -> bool {
    ops.iter().any(|op| match op.tool.as_str() {
        "peer.message" => {
            matches!(op.input["to"].as_str(), Some(to) if to == peer || to == "*")
        }
        "work.handoff" => {
            op.input["kind"] == "offer" && op.input["to"].as_str() == Some(peer)
        }
        "work.propose_agreement" => true,
        _ => false,
    })
}

/// Bind choices to the roster in the input, not the roster at adoption.
/// A settlement follows a specific ready, explicitly resumed, or actively
/// executing / same-turn woken waiting edition. A publication follows an issuer,
/// whose next public notice need not come from that edition.
pub(super) fn validate(
    snapshot: &Snapshot,
    triggers: &[String],
    publications: &[PeerPublication],
) -> Result<()> {
    validate_with_ops(snapshot, triggers, publications, &[])
}

pub(super) fn validate_with_ops(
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
                && (p["continuation"]["kind"] == "ready"
                    || p["resume_requested"] == true
                    || (p["continuation"]["kind"] == "wait"
                        && (has_active_execution(&p["execution"]) || wakes_peer(ops, peer))))
        }) {
            return Err(failure("Use the exact participation reference of an accepted peer who is ready, has resume_requested=true, or is waiting with active execution or a waking operation sent in this decision. An unresumed stopped or idle waiting peer has not undertaken another decision."));
        }
    }
    for publication in publications {
        if !peers().any(|p| p["persona"] == publication.peer) {
            return Err(failure("For on_peer_publication, copy the persona ID of another accepted participant from this input. A publication watch does not invite or resume that peer."));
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
pub(super) fn publication_peer_stopped(db: &Connection, part: &Participation) -> Result<bool> {
    Ok(publication_peer_stopped_ref(db, part)?.is_some())
}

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
        let stopped = (head.body["continuation"]["kind"] == "stop"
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
        let newer = if let Some(basis) = basis_rev {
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
        }
    }
    Ok(rows)
}
