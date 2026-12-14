//! The text of a file as the rows of a table: comma-separated values, tab-separated values
//! and JSON, the mapping of their columns to the columns of the table, and the `INSERT`
//! statements that write them.
//!
//! The parsing and the statements are plain functions of the text, the options and the
//! schema, so the window can show a preview and the statements before anything is written.
//! A value becomes a literal of the dialect through the kind of its target column, as the
//! grid writes a cell: an integer stays a number, a text is quoted and a missing value is
//! `NULL`.

use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value as Json;

use crate::data::{Dialect, TableRef, insert_literal};
use crate::protocol::Value;
use crate::schema::{Column, ColumnKind, Table};

/// What a file holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportFormat {
    #[default]
    Csv,
    Tsv,
    Json,
}

impl ImportFormat {
    /// The name of the format, as the dialog offers it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Json => "JSON",
        }
    }

    /// The separator a format reads its fields with, when it has one.
    pub fn delimiter(self) -> char {
        match self {
            Self::Csv => ',',
            Self::Tsv => '\t',
            Self::Json => ',',
        }
    }

    /// The format a file name asks for, by its suffix.
    pub fn from_path(path: &Path) -> Option<Self> {
        let suffix = path.extension()?.to_str()?.to_ascii_lowercase();
        match suffix.as_str() {
            "csv" => Some(Self::Csv),
            "tsv" | "tab" => Some(Self::Tsv),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    /// The formats of the dialog, in the order it shows them.
    pub fn all() -> [Self; 3] {
        [Self::Csv, Self::Tsv, Self::Json]
    }
}

/// How the dialog reads a file. A missing value of the file is `None`, which the statements
/// write as `NULL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportOptions {
    pub format: ImportFormat,
    /// The character between two fields of a CSV or a TSV file.
    pub delimiter: char,
    /// Whether the first line of a CSV or a TSV file names the columns.
    pub has_header: bool,
    /// Whether the spaces around a field are removed.
    pub trim_values: bool,
    /// How many rows one `INSERT` statement carries.
    pub batch_size: usize,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            format: ImportFormat::Csv,
            delimiter: ',',
            has_header: true,
            trim_values: false,
            batch_size: 100,
        }
    }
}

impl ImportOptions {
    /// The options of a format, with its usual delimiter and a header line.
    pub fn for_format(format: ImportFormat) -> Self {
        Self {
            format,
            delimiter: format.delimiter(),
            has_header: true,
            trim_values: false,
            batch_size: 100,
        }
    }

    /// The options after the user chose another format: the delimiter follows the format
    /// and the other settings stay.
    pub fn with_format(mut self, format: ImportFormat) -> Self {
        self.format = format;
        self.delimiter = format.delimiter();
        self
    }
}

/// The rows of a file and what the reader had to change or could not read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedImport {
    /// The names of the columns: the header, the keys of the JSON objects, or `col_1`, `col_2`…
    pub columns: Vec<String>,
    /// The rows, each of them as long as [`ParsedImport::columns`].
    pub rows: Vec<Vec<Option<String>>>,
    /// How many rows the file holds.
    pub total_rows: usize,
    pub warnings: Vec<String>,
}

/// One source column and the column of the table it writes, when the user chose one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnMapping {
    pub source_index: usize,
    pub source_name: String,
    pub target_column: Option<String>,
}

/// Reads the text of a file. A CSV or a TSV file may quote a field with `"`, escape a quote
/// inside it with `""`, and keep a line break inside the quotes. A JSON file holds an array
/// of objects or an array of arrays.
pub fn parse_import_text(text: &str, options: &ImportOptions) -> Result<ParsedImport, String> {
    match options.format {
        ImportFormat::Csv | ImportFormat::Tsv => {
            let (rows, unterminated) =
                parse_delimited(text, options.delimiter, options.trim_values);
            let mut warnings = Vec::new();
            if unterminated {
                warnings.push(
                    "A value misses its closing quote; the rest of the file reads as it is."
                        .to_owned(),
                );
            }
            Ok(shape_rows(rows, options.has_header, warnings))
        }
        ImportFormat::Json => parse_json(text, options.trim_values),
    }
}

/// Reads a file as UTF-8. A byte order mark at its start is removed.
pub fn parse_import_file(path: &Path, options: &ImportOptions) -> Result<ParsedImport, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    parse_import_text(text, options)
}

/// Maps the columns of a file to the columns of the table: the same name whatever its case,
/// and then the same name without underscores. A column with no such column of the table is
/// left unmapped, and no two source columns take the same target.
pub fn auto_map_columns(source_columns: &[String], table: &Table) -> Vec<ColumnMapping> {
    let mut used = vec![false; table.columns.len()];
    let mut mapping: Vec<ColumnMapping> = Vec::with_capacity(source_columns.len());
    for (source_index, source_name) in source_columns.iter().enumerate() {
        let target = find_column(source_name, table, &used);
        if let Some(index) = target {
            used[index] = true;
        }
        mapping.push(ColumnMapping {
            source_index,
            source_name: source_name.clone(),
            target_column: target.map(|index| table.columns[index].name.clone()),
        });
    }
    mapping
}

/// The index of the column of the table that the source column names, when it is not taken.
fn find_column(source: &str, table: &Table, used: &[bool]) -> Option<usize> {
    if let Some(index) = table
        .columns
        .iter()
        .enumerate()
        .find(|(index, column)| !used[*index] && column.name.eq_ignore_ascii_case(source))
        .map(|(index, _)| index)
    {
        return Some(index);
    }
    let normalized = normalize_name(source);
    table
        .columns
        .iter()
        .enumerate()
        .find_map(|(index, column)| {
            (!used[index] && normalize_name(&column.name) == normalized).then_some(index)
        })
}

/// A name without its underscores, in one case, for the second try of the mapping.
fn normalize_name(name: &str) -> String {
    name.chars()
        .filter(|character| *character != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// The statements that write the rows, one statement for every `batch_size` rows. A product
/// that reads one `VALUES` list of many rows gets one, such as PostgreSQL, MySQL, MariaDB,
/// SQLite, H2 and SQL Server; Oracle gets `INSERT ALL … SELECT 1 FROM DUAL`.
///
/// The function refuses a mapping without a target, a target the table lacks, a target that
/// is taken twice, a table column that cannot be `NULL` and has no source, and an empty set
/// of rows.
pub fn build_insert_batches(
    table: &Table,
    dialect: Dialect,
    mapping: &[ColumnMapping],
    rows: &[Vec<Option<String>>],
    batch_size: usize,
) -> Result<Vec<String>, String> {
    if rows.is_empty() {
        return Err("The file has no rows to import.".to_owned());
    }
    if batch_size == 0 {
        return Err("The size of a batch is at least one row.".to_owned());
    }
    let mut targets: Vec<(&Column, &ColumnMapping)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for mapping in mapping {
        let Some(target) = mapping.target_column.as_deref() else {
            continue;
        };
        let Some(column) = table.columns.iter().find(|column| column.name == target) else {
            return Err(format!(
                "The table has no column {target} for the column {}.",
                mapping.source_name
            ));
        };
        if !seen.insert(column.name.as_str()) {
            return Err(format!(
                "Two source columns write the column {target}; choose one of them."
            ));
        }
        if column.kind == ColumnKind::Binary {
            return Err(format!(
                "The column {target} holds binary values, which a text file cannot import."
            ));
        }
        targets.push((column, mapping));
    }
    if targets.is_empty() {
        return Err("Choose at least one target column.".to_owned());
    }
    let missing: Vec<&str> = table
        .columns
        .iter()
        .filter(|column| !column.nullable && !seen.contains(column.name.as_str()))
        .map(|column| column.name.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "The table needs the column(s) {}: choose a source column for each of them.",
            missing.join(", ")
        ));
    }

    let table_ref = TableRef::new(table.schema.clone(), table.name.clone());
    let columns: Vec<Column> = targets
        .iter()
        .map(|(column, _)| (*column).clone())
        .collect();
    let names: Vec<String> = columns
        .iter()
        .map(|column| dialect.quote_name(&column.name))
        .collect();
    let prefix = format!(
        "INSERT INTO {} ({}) VALUES (",
        table_ref.qualified(dialect),
        names.join(", ")
    );
    let qualified = table_ref.qualified(dialect);

    let mut batches = Vec::new();
    for chunk in rows.chunks(batch_size) {
        let mut values = Vec::with_capacity(chunk.len());
        for row in chunk {
            let values_of_row: Vec<Value> = targets
                .iter()
                .map(|(column, mapping)| {
                    match row
                        .get(mapping.source_index)
                        .and_then(|value| value.as_deref())
                    {
                        Some(text) => import_value(column, text),
                        None => Ok(Value::Null),
                    }
                })
                .collect::<Result<_, _>>()?;
            let statement = insert_literal(dialect, &table_ref, &columns, &values_of_row);
            let values_of_row = statement
                .strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix(')'))
                .ok_or_else(|| "A value cannot be written as a literal.".to_owned())?;
            values.push(values_of_row.to_owned());
        }
        if dialect == Dialect::Oracle {
            let mut statement = String::from("INSERT ALL\n");
            for values_of_row in &values {
                statement.push_str(&format!(
                    "  INTO {qualified} ({}) VALUES ({values_of_row})\n",
                    names.join(", ")
                ));
            }
            statement.push_str("SELECT 1 FROM DUAL;");
            batches.push(statement);
        } else {
            let body: Vec<String> = values
                .iter()
                .map(|values_of_row| format!("  ({values_of_row})"))
                .collect();
            batches.push(format!(
                "INSERT INTO {qualified} ({}) VALUES\n{};",
                names.join(", "),
                body.join(",\n")
            ));
        }
    }
    Ok(batches)
}

/// One text of a file as the value of its column, read the way the kind of the column says.
fn import_value(column: &Column, text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    match column.kind {
        ColumnKind::Integer => {
            if trimmed.is_empty() {
                return Ok(Value::Null);
            }
            trimmed.parse::<i64>().map(Value::Integer).map_err(|_| {
                format!(
                    "{trimmed} is not a whole number for the column {}.",
                    column.name
                )
            })
        }
        ColumnKind::Decimal | ColumnKind::Number => {
            if trimmed.is_empty() {
                return Ok(Value::Null);
            }
            if is_number(trimmed) {
                Ok(Value::Decimal(trimmed.to_owned()))
            } else {
                Err(format!(
                    "{trimmed} is not a number for the column {}.",
                    column.name
                ))
            }
        }
        ColumnKind::Boolean => match trimmed.to_ascii_lowercase().as_str() {
            "" => Ok(Value::Null),
            "true" | "t" | "1" | "yes" => Ok(Value::Boolean(true)),
            "false" | "f" | "0" | "no" => Ok(Value::Boolean(false)),
            _ => Err(format!(
                "{trimmed} is not true or false for the column {}.",
                column.name
            )),
        },
        ColumnKind::Date => Ok(non_empty(trimmed, Value::Date)),
        ColumnKind::Time => Ok(non_empty(trimmed, Value::Time)),
        ColumnKind::Timestamp => Ok(non_empty(trimmed, Value::Timestamp)),
        ColumnKind::Text | ColumnKind::Other => Ok(Value::Text(text.to_owned())),
        ColumnKind::Binary => Err(format!(
            "The column {} holds binary values, which a text file cannot import.",
            column.name
        )),
    }
}

/// A date, a time or a timestamp, or `NULL` for an empty field.
fn non_empty(text: &str, value: fn(String) -> Value) -> Value {
    if text.is_empty() {
        Value::Null
    } else {
        value(text.to_owned())
    }
}

/// Whether a text is a number a product reads as one.
fn is_number(text: &str) -> bool {
    text.parse::<f64>().is_ok_and(f64::is_finite)
}

/// A field of a CSV or a TSV line and whether it was quoted, which tells an empty value from
/// an empty quoted one.
fn finish_field(field: &mut String, quoted: bool, trim: bool) -> Option<String> {
    let text = std::mem::take(field);
    let text = if trim { text.trim().to_owned() } else { text };
    if text.is_empty() && !quoted {
        None
    } else {
        Some(text)
    }
}

/// The lines of a CSV or a TSV text. An empty line is left out, and a line break inside the
/// quotes stays in its field.
fn parse_delimited(text: &str, delimiter: char, trim: bool) -> (Vec<Vec<Option<String>>>, bool) {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut in_quotes = false;
    let mut has_content = false;
    let mut unterminated = false;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if in_quotes {
            match character {
                '"' => {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        field.push('"');
                    } else {
                        in_quotes = false;
                    }
                }
                other => field.push(other),
            }
            continue;
        }
        match character {
            '"' => {
                in_quotes = true;
                quoted = true;
                has_content = true;
            }
            '\r' | '\n' => {
                if character == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(finish_field(&mut field, quoted, trim));
                quoted = false;
                if has_content {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
                has_content = false;
            }
            other if other == delimiter => {
                row.push(finish_field(&mut field, quoted, trim));
                quoted = false;
                has_content = true;
            }
            other => {
                field.push(other);
                has_content = true;
            }
        }
    }
    if in_quotes {
        unterminated = true;
    }
    if has_content || !row.is_empty() || !field.is_empty() || quoted {
        row.push(finish_field(&mut field, quoted, trim));
        rows.push(row);
    }
    (rows, unterminated)
}

/// The rows of a CSV or a TSV text with the names of their columns, the rows padded to the
/// longest one and a note for every line that did not fit.
fn shape_rows(
    mut rows: Vec<Vec<Option<String>>>,
    has_header: bool,
    mut warnings: Vec<String>,
) -> ParsedImport {
    if rows.is_empty() {
        return ParsedImport {
            warnings,
            ..ParsedImport::default()
        };
    }
    let header = if has_header {
        rows.remove(0)
    } else {
        Vec::new()
    };
    let width = rows
        .iter()
        .map(Vec::len)
        .chain(std::iter::once(header.len()))
        .max()
        .unwrap_or(0);
    let total_rows = rows.len();
    let mut ragged = 0;
    let mut columns = Vec::with_capacity(width);
    for index in 0..width {
        let name = header.get(index).and_then(|name| name.clone());
        columns.push(name.unwrap_or_else(|| format!("col_{}", index + 1)));
    }
    for row in &mut rows {
        if row.len() > width {
            ragged += 1;
            row.truncate(width);
        } else if row.len() < width {
            if !row.is_empty() {
                ragged += 1;
            }
            row.resize(width, None);
        }
    }
    if ragged > 0 {
        warnings.push(format!(
            "{ragged} line(s) of the file have another number of fields than the first one."
        ));
    }
    ParsedImport {
        columns,
        rows,
        total_rows,
        warnings,
    }
}

/// The rows of a JSON text: an array of objects or an array of arrays. A nested array or
/// object becomes its JSON text.
fn parse_json(text: &str, trim: bool) -> Result<ParsedImport, String> {
    let table: JsonTable = serde_json::from_str(text)
        .map_err(|error| format!("The JSON file cannot be read: {error}"))?;
    if table.rows.is_empty() {
        return Ok(ParsedImport::default());
    }
    let mut warnings = Vec::new();
    let objects = table
        .rows
        .iter()
        .any(|row| matches!(row, JsonRow::Object(_)));
    let mut nested = 0;
    let parsed = if objects {
        let mut columns: Vec<String> = Vec::new();
        for row in &table.rows {
            if let JsonRow::Object(fields) = row {
                for (key, _) in fields {
                    if !columns.contains(key) {
                        columns.push(key.clone());
                    }
                }
            }
        }
        let mut rows = Vec::with_capacity(table.rows.len());
        for row in &table.rows {
            match row {
                JsonRow::Object(fields) => rows.push(
                    columns
                        .iter()
                        .map(|column| {
                            fields
                                .iter()
                                .find(|(key, _)| key == column)
                                .and_then(|(_, cell)| {
                                    nested += usize::from(cell.nested);
                                    cell.text.clone()
                                })
                        })
                        .collect::<Vec<_>>(),
                ),
                JsonRow::Array(_) => {
                    warnings.push(
                        "An array among the objects of the file reads as empty values.".to_owned(),
                    );
                    rows.push(vec![None; columns.len()]);
                }
            }
        }
        ParsedImport {
            columns,
            rows,
            total_rows: table.rows.len(),
            warnings,
        }
    } else {
        let width = table
            .rows
            .iter()
            .map(|row| match row {
                JsonRow::Array(values) => values.len(),
                JsonRow::Object(fields) => fields.len(),
            })
            .max()
            .unwrap_or(0);
        let columns: Vec<String> = (1..=width).map(|index| format!("col_{index}")).collect();
        let mut rows = Vec::with_capacity(table.rows.len());
        for row in &table.rows {
            let mut values = Vec::with_capacity(width);
            match row {
                JsonRow::Array(cells) => {
                    for cell in cells {
                        nested += usize::from(cell.nested);
                        values.push(cell.text.clone());
                    }
                }
                JsonRow::Object(_) => {
                    warnings.push(
                        "An object among the arrays of the file reads as empty values.".to_owned(),
                    );
                }
            }
            values.resize(width, None);
            rows.push(values);
        }
        ParsedImport {
            columns,
            rows,
            total_rows: table.rows.len(),
            warnings,
        }
    };
    let mut parsed = parsed;
    if trim {
        parsed.rows = parsed
            .rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|value| value.map(|text| text.trim().to_owned()))
                    .collect()
            })
            .collect();
    }
    if nested > 0 {
        parsed.warnings.push(format!(
            "{nested} value(s) of the file hold an array or an object; they read as JSON text."
        ));
    }
    Ok(parsed)
}

/// The top array of a JSON file, with the order of the keys of an object kept.
struct JsonTable {
    rows: Vec<JsonRow>,
}

enum JsonRow {
    Object(Vec<(String, JsonCell)>),
    Array(Vec<JsonCell>),
}

struct JsonCell {
    text: Option<String>,
    nested: bool,
}

impl JsonCell {
    fn of(value: Json) -> Self {
        match value {
            Json::Null => Self {
                text: None,
                nested: false,
            },
            Json::String(text) => Self {
                text: Some(text),
                nested: false,
            },
            Json::Bool(boolean) => Self {
                text: Some(boolean.to_string()),
                nested: false,
            },
            Json::Number(number) => Self {
                text: Some(number.to_string()),
                nested: false,
            },
            nested => Self {
                text: Some(nested.to_string()),
                nested: true,
            },
        }
    }
}

impl<'de> Deserialize<'de> for JsonTable {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RowsVisitor;

        impl<'de> Visitor<'de> for RowsVisitor {
            type Value = JsonTable;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an array of objects or an array of arrays")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut rows = Vec::new();
                while let Some(row) = seq.next_element::<JsonRow>()? {
                    rows.push(row);
                }
                Ok(JsonTable { rows })
            }
        }

        deserializer.deserialize_seq(RowsVisitor)
    }
}

impl<'de> Deserialize<'de> for JsonRow {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RowVisitor;

        impl<'de> Visitor<'de> for RowVisitor {
            type Value = JsonRow;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an object or an array")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut fields = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    let value: Json = map.next_value()?;
                    fields.push((key, JsonCell::of(value)));
                }
                Ok(JsonRow::Object(fields))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = seq.next_element::<Json>()? {
                    values.push(JsonCell::of(value));
                }
                Ok(JsonRow::Array(values))
            }
        }

        deserializer.deserialize_any(RowVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnKind;

    fn column(name: &str, kind: ColumnKind, nullable: bool, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: "VARCHAR".into(),
            kind,
            nullable,
            primary_key,
        }
    }

    fn owners() -> Table {
        Table {
            schema: "PUBLIC".into(),
            name: "OWNERS".into(),
            columns: vec![
                column("ID", ColumnKind::Integer, false, true),
                column("NAME", ColumnKind::Text, false, false),
                column("NOTE", ColumnKind::Text, true, false),
            ],
            ..Table::default()
        }
    }

    fn csv() -> ImportOptions {
        ImportOptions {
            format: ImportFormat::Csv,
            delimiter: ',',
            has_header: true,
            trim_values: false,
            batch_size: 100,
        }
    }

    fn row(values: &[Option<&str>]) -> Vec<Option<String>> {
        values
            .iter()
            .map(|value| value.map(str::to_owned))
            .collect()
    }

    #[test]
    fn a_csv_keeps_the_commas_and_quotes_inside_the_quotes() {
        let text = "id;name;note\n1;\"Ann; A\";\"a \"\"quote\"\"\"\n2;\"Bob\nline\";\n\n";
        let options = ImportOptions {
            delimiter: ';',
            ..csv()
        };
        let parsed = parse_import_text(text, &options).expect("the text is CSV");

        assert_eq!(parsed.columns, ["id", "name", "note"]);
        assert_eq!(parsed.total_rows, 2);
        assert_eq!(
            parsed.rows,
            vec![
                row(&[Some("1"), Some("Ann; A"), Some("a \"quote\"")]),
                row(&[Some("2"), Some("Bob\nline"), None]),
            ]
        );
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    }

    #[test]
    fn a_tsv_separates_the_fields_with_tabs_and_names_columns_without_a_header() {
        let text = "1\tAnn\n2\tBob\n";
        let options = ImportOptions {
            format: ImportFormat::Tsv,
            delimiter: '\t',
            has_header: false,
            trim_values: true,
            batch_size: 100,
        };
        let parsed = parse_import_text(text, &options).expect("the text is TSV");

        assert_eq!(parsed.columns, ["col_1", "col_2"]);
        assert_eq!(
            parsed.rows,
            vec![
                row(&[Some("1"), Some("Ann")]),
                row(&[Some("2"), Some("Bob")])
            ]
        );
        assert_eq!(parsed.total_rows, 2);
    }

    #[test]
    fn a_json_array_of_objects_takes_every_key_in_the_order_of_the_file() {
        let text = r#"[{"id": 1, "name": "Ann"}, {"id": 2, "note": null, "name": "Bob"}]"#;
        let options = ImportOptions::for_format(ImportFormat::Json);
        let parsed = parse_import_text(text, &options).expect("the text is JSON");

        assert_eq!(parsed.columns, ["id", "name", "note"]);
        assert_eq!(
            parsed.rows,
            vec![
                row(&[Some("1"), Some("Ann"), None]),
                row(&[Some("2"), Some("Bob"), None])
            ]
        );
        assert_eq!(parsed.total_rows, 2);
    }

    #[test]
    fn a_json_array_of_arrays_generates_the_column_names() {
        let text = r#"[[1, "Ann", true], [2, null, false]]"#;
        let options = ImportOptions::for_format(ImportFormat::Json);
        let parsed = parse_import_text(text, &options).expect("the text is JSON");

        assert_eq!(parsed.columns, ["col_1", "col_2", "col_3"]);
        assert_eq!(
            parsed.rows,
            vec![
                row(&[Some("1"), Some("Ann"), Some("true")]),
                row(&[Some("2"), None, Some("false")]),
            ]
        );
    }

    #[test]
    fn a_json_object_that_is_not_an_array_is_refused() {
        let options = ImportOptions::for_format(ImportFormat::Json);
        let error = parse_import_text(r#"{"id": 1}"#, &options).expect_err("not an array");

        assert!(error.contains("JSON"), "{error}");
    }

    #[test]
    fn the_mapping_ignores_the_case_and_the_underscores_and_leaves_the_rest_empty() {
        let table = owners();
        let sources = [
            "id".to_owned(),
            "Name".to_owned(),
            "not_a_column".to_owned(),
            "NAME".to_owned(),
        ];
        let mapping = auto_map_columns(&sources, &table);

        assert_eq!(mapping[0].target_column.as_deref(), Some("ID"));
        assert_eq!(mapping[1].target_column.as_deref(), Some("NAME"));
        assert_eq!(mapping[2].target_column, None);
        assert_eq!(
            mapping[3].target_column, None,
            "a target is taken by one source column only"
        );
    }

    #[test]
    fn a_batch_inserts_the_rows_and_escapes_the_text() {
        let table = owners();
        let mapping = auto_map_columns(
            &["id".to_owned(), "name".to_owned(), "note".to_owned()],
            &table,
        );
        let rows = vec![
            row(&[Some("1"), Some("Ann, \"A\""), None]),
            row(&[Some("2"), Some("it's"), Some("a\\b")]),
        ];

        let batches =
            build_insert_batches(&table, Dialect::PostgreSql, &mapping, &rows, 100).unwrap();

        assert_eq!(
            batches,
            [concat!(
                "INSERT INTO \"PUBLIC\".\"OWNERS\" (\"ID\", \"NAME\", \"NOTE\") VALUES\n",
                "  (1, 'Ann, \"A\"', NULL),\n",
                "  (2, 'it''s', 'a\\b');"
            )]
        );
    }

    #[test]
    fn a_my_sql_batch_doubles_a_backslash_and_a_h2_batch_reads_as_a_number() {
        let table = owners();
        let mapping = auto_map_columns(
            &["id".to_owned(), "name".to_owned(), "note".to_owned()],
            &table,
        );
        let rows = vec![row(&[Some("1"), Some("a\\b"), None])];

        let my_sql = build_insert_batches(&table, Dialect::MySql, &mapping, &rows, 100).unwrap();
        assert_eq!(
            my_sql,
            [concat!(
                "INSERT INTO `PUBLIC`.`OWNERS` (`ID`, `NAME`, `NOTE`) VALUES\n",
                "  (1, 'a\\\\b', NULL);"
            )]
        );

        let h2 = build_insert_batches(&table, Dialect::H2, &mapping, &rows, 100).unwrap();
        assert!(h2[0].contains("(1, 'a\\b', NULL)"), "{}", h2[0]);
    }

    #[test]
    fn a_batch_is_split_and_oracle_gets_insert_all() {
        let table = owners();
        let mapping = auto_map_columns(&["id".to_owned(), "name".to_owned()], &table);
        let rows = vec![
            row(&[Some("1"), Some("Ann")]),
            row(&[Some("2"), Some("Bob")]),
            row(&[Some("3"), Some("Cid")]),
        ];

        let batches =
            build_insert_batches(&table, Dialect::PostgreSql, &mapping, &rows, 2).unwrap();
        assert_eq!(batches.len(), 2);
        assert!(
            batches[0].contains("(1, 'Ann'),\n  (2, 'Bob')"),
            "{}",
            batches[0]
        );
        assert!(batches[1].contains("(3, 'Cid')"), "{}", batches[1]);

        let oracle = build_insert_batches(&table, Dialect::Oracle, &mapping, &rows, 100).unwrap();
        assert!(oracle[0].starts_with("INSERT ALL\n"), "{}", oracle[0]);
        assert!(
            oracle[0].contains("INTO \"PUBLIC\".\"OWNERS\""),
            "{}",
            oracle[0]
        );
        assert!(oracle[0].ends_with("SELECT 1 FROM DUAL;"), "{}", oracle[0]);
    }

    #[test]
    fn a_mapping_without_a_target_or_with_an_empty_set_is_refused() {
        let table = owners();
        let mapping = auto_map_columns(&["other".to_owned()], &table);

        assert_eq!(
            build_insert_batches(&table, Dialect::H2, &mapping, &[row(&[Some("1")])], 100),
            Err("Choose at least one target column.".to_owned())
        );
    }

    #[test]
    fn a_not_null_column_without_a_source_is_refused() {
        let table = owners();
        let mapping = auto_map_columns(&["id".to_owned()], &table);
        let error = build_insert_batches(&table, Dialect::H2, &mapping, &[row(&[Some("1")])], 100)
            .expect_err("the name has no source");

        assert!(error.contains("NAME"), "{error}");
    }

    #[test]
    fn a_value_of_another_kind_than_its_column_is_refused() {
        let table = owners();
        let mapping = auto_map_columns(&["id".to_owned(), "name".to_owned()], &table);
        let error = build_insert_batches(
            &table,
            Dialect::H2,
            &mapping,
            &[row(&[Some("not a number"), Some("Ann")])],
            100,
        )
        .expect_err("the id is not a number");

        assert!(error.contains("not a number"), "{error}");
    }

    #[test]
    fn the_file_of_a_path_is_read_without_its_byte_order_mark() {
        let folder = test_support::TempDir::new("database-import");
        let path = folder.path().join("owners.csv");
        std::fs::write(&path, "\u{feff}id,name\n1,Ann\n").expect("the file is written");
        let parsed = parse_import_file(&path, &csv()).expect("the file is CSV");

        assert_eq!(parsed.columns, ["id", "name"]);
        assert_eq!(parsed.rows, vec![row(&[Some("1"), Some("Ann")])]);
    }
}
