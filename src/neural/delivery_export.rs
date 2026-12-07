//! Save a collection of issued editions, each in its own directory. The
//! collection is not a new integrated package or a review of the designs.
use super::{
    archive, failure, human_requests, issued_files::Edition, package_review, store, Result,
};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs::File,
    io::Write,
    path::{Component, Path, PathBuf},
};

#[derive(Serialize)]
pub struct Exported {
    pub directory: PathBuf,
    pub delivery_count: usize,
    pub artifact_count: usize,
    pub manifest: &'static str,
}

/// CLI callers select an activity at command time. A desktop save dialog
/// additionally pins the handles and record digests it offered for export.
pub fn collection(
    root: &Path,
    directory: &Path,
    work: Option<&str>,
    listed: Option<&BTreeMap<String, String>>,
) -> Result<Exported> {
    let db = store::open_inspection(root)?;
    if let Some(id) = work {
        store::required(&db, "work", id)?;
    }
    let deliveries: Vec<_> = store::list(&db, "delivery")?
        .into_iter()
        .filter(|r| work.is_none_or(|w| r.body["work"] == w))
        .collect();
    if let Some(listed) = listed {
        if listed.len() != deliveries.len()
            || deliveries
                .iter()
                .any(|d| listed.get(&d.reference.handle()) != Some(&d.reference.digest))
        {
            return Err(failure("The issued editions changed since this export was opened. Reopen Export deliveries to see the current selection. Nothing was saved."));
        }
    }
    if deliveries.is_empty() {
        return Err(failure(
            "No issued deliveries in this selection. Nothing was exported.",
        ));
    }
    let parent = archive::parent(directory);
    let stage = tempfile::Builder::new()
        .prefix(".personas-export-")
        .tempdir_in(parent)?;
    let mut manifest = Vec::new();
    let mut reviews = BTreeMap::new();
    let mut later_editions = BTreeMap::new();
    for head in &deliveries {
        let reference = head.reference.handle();
        let edition = Edition::open(&db, &reference)?;
        if head.reference != edition.verified.issue.record.reference {
            return Err(failure(format!(
                "The listed delivery differs from its exact issued edition: {reference}"
            )));
        }
        let folder_name = reference.replace([':', '@'], "_");
        if folder_name.is_empty() || folder_name.contains(['/', '\\', '\0']) {
            return Err(failure(format!(
                "Invalid export folder name derived from delivery reference: {reference}"
            )));
        }
        let folder = PathBuf::from(&folder_name);
        let mut comps = folder.components();
        if !matches!(comps.next(), Some(Component::Normal(_))) || comps.next().is_some() {
            return Err(failure(format!(
                "Invalid export folder name derived from delivery reference: {reference}"
            )));
        }
        // Use the same validated portable member tree as a single-package
        // export. Read and verify one file at a time, even across many issues.
        for (name, member) in human_requests::files(&db, edition.members())? {
            let relative = folder.join(name);
            let asset = store::exact(&db, &member)?;
            let (source, bytes) = edition.read(&member, None)?;
            let path = stage.path().join(&relative);
            let parent_dir = path
                .parent()
                .ok_or_else(|| failure("Export artifact path has no parent directory"))?;
            std::fs::create_dir_all(parent_dir)?;
            let mut file = File::create_new(path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            manifest.push(
                json!({"delivery":reference,"reference":member,"export_path":relative,
                "metadata":asset.body,"bytes":bytes.len(),"sha256":source.sha256}),
            );
        }
        let notes = package_review::edition_notes(&db, &edition.verified)?;
        if !notes.reviews.is_empty() { reviews.insert(reference.clone(), notes.reviews); }
        if !notes.citations.is_empty() {
            let rows = notes.citations.iter().map(|e| e.detail(&reference)).collect::<Result<Vec<_>>>()?;
            later_editions.insert(reference, rows);
        }
    }
    let operators = store::operator_review_history(
        &db,
        &deliveries.iter().map(|d| d.reference.handle()).collect(),
    )?;
    let value = json!({"deliveries":deliveries,"delivery_mandates":store::delivery_mandates(&db, work)?,
        "package_reviews":reviews,"later_editions_citing_this_issue":later_editions,"operator_review_history":operators,"artifacts":manifest,"quality_verified_by_export":false});
    drop(db);
    let mut index = File::create_new(stage.path().join("manifest.json"))?;
    serde_json::to_writer_pretty(&mut index, &value)?;
    index.sync_all()?;
    drop(index);
    archive::publish_directory(stage.path(), directory)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(Exported {
        directory: directory.to_owned(),
        delivery_count: deliveries.len(),
        artifact_count: manifest.len(),
        manifest: "manifest.json",
    })
}
