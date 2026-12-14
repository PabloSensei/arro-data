//! The connections of a project as a file the user moves to another project or another
//! machine: a JSON bundle of the sources, and the merge of such a bundle into the sources
//! of a project.
//!
//! A bundle carries no password: a [`Source`] has no password to write, and the secrets of
//! the store are not a part of it. An unknown field of a bundle, a password of an older
//! product among them, is dropped when the file is read.

use serde::{Deserialize, Serialize};

use crate::sources::{Source, SourceId};

/// The version an export writes and the newest version a read accepts.
pub const BUNDLE_VERSION: u32 = 1;

/// What an export writes and an import reads: the sources and the version of the format.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcesBundle {
    pub version: u32,
    pub sources: Vec<Source>,
}

/// What a merge added and what it left alone because the project has the connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportSourcesReport {
    pub added: usize,
    pub skipped_existing: usize,
}

/// The sources as the text of a bundle, with an indentation that a person can read.
pub fn export_sources_json(sources: &[Source]) -> Result<String, String> {
    let bundle = SourcesBundle {
        version: BUNDLE_VERSION,
        sources: sources.to_vec(),
    };
    serde_json::to_string_pretty(&bundle)
        .map_err(|error| format!("The sources cannot be written as JSON: {error}."))
}

/// The sources of a bundle. A file of a newer version is refused, so that a field this
/// product does not know yet is never dropped silently.
pub fn parse_sources_json(json: &str) -> Result<Vec<Source>, String> {
    let bundle: SourcesBundle = serde_json::from_str(json)
        .map_err(|error| format!("The file is not a bundle of sources: {error}."))?;
    if bundle.version > BUNDLE_VERSION {
        return Err(format!(
            "The file was written by a newer version of the product (version {}).",
            bundle.version
        ));
    }
    Ok(bundle.sources)
}

/// Adds the sources of a bundle to the sources of the project. A connection the project
/// already has, with the same product, address and user, is skipped. A source with a name
/// or an id the project uses gets a number after it, so that imported sources never
/// replace or duplicate the ones the user has.
pub fn merge_imported_sources(
    existing: &mut Vec<Source>,
    incoming: Vec<Source>,
) -> ImportSourcesReport {
    let mut report = ImportSourcesReport::default();
    for mut source in incoming {
        if existing
            .iter()
            .any(|current| same_connection(current, &source))
        {
            report.skipped_existing += 1;
            continue;
        }
        source.name = unique_name(existing, &source.name);
        source.id = unique_id(existing, &source.id);
        existing.push(source);
        report.added += 1;
    }
    report
}

/// Whether two sources point at the same connection, whatever their names and ids say.
fn same_connection(current: &Source, incoming: &Source) -> bool {
    current.kind == incoming.kind
        && current.url.trim() == incoming.url.trim()
        && current.user == incoming.user
}

fn unique_name(existing: &[Source], name: &str) -> String {
    let taken = |candidate: &str| {
        existing
            .iter()
            .any(|source| source.name.eq_ignore_ascii_case(candidate))
    };
    if !taken(name) {
        return name.to_owned();
    }
    let mut number = 2u32;
    loop {
        let candidate = format!("{name} ({number})");
        if !taken(&candidate) {
            return candidate;
        }
        number = number.saturating_add(1);
    }
}

fn unique_id(existing: &[Source], id: &SourceId) -> SourceId {
    if !existing.iter().any(|source| source.id == *id) {
        return id.clone();
    }
    let base = id.as_str();
    let mut number = 2u32;
    loop {
        let candidate = SourceId::new(format!("{base}-{number}"));
        if !existing.iter().any(|source| source.id == candidate) {
            return candidate;
        }
        number = number.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::DriverKind;

    fn source(id: &str, name: &str, url: &str, user: &str) -> Source {
        Source {
            id: SourceId::new(id),
            name: name.into(),
            kind: DriverKind::PostgreSql,
            url: url.into(),
            user: user.into(),
            module: Some("app".into()),
            driver_jar: None,
        }
    }

    fn sample() -> Vec<Source> {
        vec![
            source("shop", "Shop", "jdbc:postgresql://db/shop", "admin"),
            source(
                "reports",
                "Reports",
                "jdbc:postgresql://db/reports",
                "reader",
            ),
        ]
    }

    #[test]
    fn an_export_reads_back_and_carries_no_password() {
        let text = export_sources_json(&sample()).expect("the sources are written");

        assert!(text.contains("\"version\": 1"), "{text}");
        assert!(
            !text.to_ascii_lowercase().contains("password"),
            "a bundle never carries a password: {text}"
        );
        assert_eq!(parse_sources_json(&text).unwrap(), sample());
    }

    #[test]
    fn a_file_that_is_not_a_bundle_says_that_much() {
        let error = parse_sources_json("{not json").unwrap_err();
        assert!(
            error.starts_with("The file is not a bundle of sources:"),
            "{error}"
        );
    }

    #[test]
    fn a_bundle_of_a_newer_version_is_refused() {
        let text = r#"{"version": 99, "sources": []}"#;
        let error = parse_sources_json(text).unwrap_err();
        assert_eq!(
            error,
            "The file was written by a newer version of the product (version 99)."
        );
    }

    #[test]
    fn a_password_field_of_an_older_file_is_dropped() {
        let text = concat!(
            r#"{"version": 1, "sources": [{"#,
            r#""id": "shop", "name": "Shop", "kind": "PostgreSql","#,
            r#""url": "jdbc:postgresql://db/shop", "user": "admin","#,
            r#""module": null, "driver_jar": null, "password": "secret"}]}"#
        );
        let sources = parse_sources_json(text).expect("the rest of the source is read");
        assert_eq!(sources.len(), 1);
        let written = export_sources_json(&sources).unwrap();
        assert!(!written.contains("secret"), "{written}");
    }

    #[test]
    fn the_same_connection_is_not_added_twice() {
        let mut existing = sample();
        let report = merge_imported_sources(&mut existing, sample());

        assert_eq!(report.added, 0);
        assert_eq!(report.skipped_existing, 2);
        assert_eq!(existing.len(), 2);
    }

    #[test]
    fn a_name_and_an_id_the_project_uses_are_made_unique() {
        let mut existing = sample();
        let report = merge_imported_sources(
            &mut existing,
            vec![source(
                "shop",
                "Shop",
                "jdbc:postgresql://other/shop",
                "admin",
            )],
        );

        assert_eq!(report.added, 1);
        assert_eq!(report.skipped_existing, 0);
        let added = existing.last().expect("the source is added");
        assert_eq!(added.name, "Shop (2)");
        assert_eq!(added.id.as_str(), "shop-2");
        assert_eq!(added.url, "jdbc:postgresql://other/shop");
    }

    #[test]
    fn a_source_of_another_user_is_another_connection() {
        let mut existing = sample();
        let report = merge_imported_sources(
            &mut existing,
            vec![source(
                "shop-admin",
                "Shop Admin",
                "jdbc:postgresql://db/shop",
                "other",
            )],
        );

        assert_eq!(report.added, 1);
        assert_eq!(existing.len(), 3);
    }

    #[test]
    fn an_empty_project_takes_the_whole_bundle() {
        let mut existing = Vec::new();
        let report = merge_imported_sources(&mut existing, sample());

        assert_eq!(report.added, 2);
        assert_eq!(report.skipped_existing, 0);
        assert_eq!(existing, sample());
    }

    #[test]
    fn the_same_name_twice_in_a_bundle_is_numbered_in_order() {
        let mut existing = Vec::new();
        let report = merge_imported_sources(
            &mut existing,
            vec![
                source("a", "Shop", "jdbc:postgresql://db/a", "admin"),
                source("b", "Shop", "jdbc:postgresql://db/b", "admin"),
            ],
        );

        assert_eq!(report.added, 2);
        assert_eq!(existing[0].name, "Shop");
        assert_eq!(existing[1].name, "Shop (2)");
    }
}
