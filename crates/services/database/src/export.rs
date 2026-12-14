//! The text of a result as a file: comma-separated values, tab-separated values, JSON,
//! Markdown, the `INSERT` statements of its rows or an HTML table.
//!
//! An export reads the whole statement again, so its text may be long. [`Exporter`]
//! builds it one batch at a time and the window writes it once: the rows are never kept
//! twice.

use serde_json::Value as Json;

use crate::data::{Dialect, TableRef, insert_literal};
use crate::protocol::Value;
use crate::schema::Column;

/// What an export writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportFormat {
    #[default]
    Csv,
    Tsv,
    Json,
    Markdown,
    SqlInsert,
    Html,
}

impl ExportFormat {
    /// The name of the format, as the dialog offers it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Json => "JSON",
            Self::Markdown => "Markdown",
            Self::SqlInsert => "SQL INSERT",
            Self::Html => "HTML",
        }
    }

    /// The suffix of the file of the format.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
            Self::Markdown => "md",
            Self::SqlInsert => "sql",
            Self::Html => "html",
        }
    }

    /// The formats of the dialog, in the order it shows them.
    pub fn all() -> [Self; 6] {
        [
            Self::Csv,
            Self::Tsv,
            Self::Json,
            Self::Markdown,
            Self::SqlInsert,
            Self::Html,
        ]
    }
}

/// The text of an export, built from the columns and then from each batch of rows. A
/// missing value is an empty field of a CSV or a TSV, `null` of the JSON, an empty cell of
/// the Markdown and HTML tables and `NULL` of a statement.
pub struct Exporter {
    format: ExportFormat,
    dialect: Dialect,
    /// The table the statements insert into, when the result is of one table.
    table: TableRef,
    columns: Vec<Column>,
    text: String,
    rows: usize,
}

impl Exporter {
    pub fn new(format: ExportFormat, dialect: Dialect, table: TableRef) -> Self {
        Self {
            format,
            dialect,
            table,
            columns: Vec::new(),
            text: String::new(),
            rows: 0,
        }
    }

    /// The columns of the result. A format with a header writes it here.
    pub fn start(&mut self, columns: &[Column]) {
        self.columns = columns.to_vec();
        if self.format == ExportFormat::Html {
            self.text.push_str("<table>\n<thead>\n<tr>");
            for column in columns {
                self.text.push_str("<th>");
                self.text.push_str(&html_field(&column.name));
                self.text.push_str("</th>");
            }
            self.text.push_str("</tr>\n</thead>\n<tbody>\n");
            return;
        }
        if columns.is_empty() {
            return;
        }
        match self.format {
            ExportFormat::Csv => {
                let names: Vec<String> = columns
                    .iter()
                    .map(|column| csv_field(&column.name))
                    .collect();
                self.text.push_str(&names.join(","));
                self.text.push('\n');
            }
            ExportFormat::Tsv => {
                let names: Vec<String> = columns
                    .iter()
                    .map(|column| tsv_field(&column.name))
                    .collect();
                self.text.push_str(&names.join("\t"));
                self.text.push('\n');
            }
            ExportFormat::Json => self.text.push_str("[\n"),
            ExportFormat::Markdown => {
                let names: Vec<String> = columns
                    .iter()
                    .map(|column| markdown_field(&column.name))
                    .collect();
                self.text.push_str(&format!("| {} |\n", names.join(" | ")));
                let rule = vec!["---"; columns.len()].join(" | ");
                self.text.push_str(&format!("| {rule} |\n"));
            }
            ExportFormat::SqlInsert | ExportFormat::Html => {}
        }
    }

    /// Adds one row of the result.
    pub fn push(&mut self, row: &[Value]) {
        if self.columns.is_empty() {
            return;
        }
        match self.format {
            ExportFormat::Csv => {
                let fields: Vec<String> = row
                    .iter()
                    .map(|value| match value {
                        Value::Null => String::new(),
                        other => csv_field(&other.text()),
                    })
                    .collect();
                self.text.push_str(&fields.join(","));
                self.text.push('\n');
            }
            ExportFormat::Tsv => {
                let fields: Vec<String> = row
                    .iter()
                    .map(|value| match value {
                        Value::Null => String::new(),
                        other => tsv_field(&other.text()),
                    })
                    .collect();
                self.text.push_str(&fields.join("\t"));
                self.text.push('\n');
            }
            ExportFormat::Markdown => {
                let fields: Vec<String> = row
                    .iter()
                    .map(|value| match value {
                        Value::Null => String::new(),
                        other => markdown_field(&other.text()),
                    })
                    .collect();
                self.text.push_str(&format!("| {} |\n", fields.join(" | ")));
            }
            ExportFormat::Json => {
                if self.rows > 0 {
                    self.text.push_str(",\n");
                }
                // The order of the columns is kept, so the file reads like the grid.
                self.text.push('{');
                for (index, (column, value)) in self.columns.iter().zip(row).enumerate() {
                    if index > 0 {
                        self.text.push_str(", ");
                    }
                    self.text
                        .push_str(&Json::from(column.name.clone()).to_string());
                    self.text.push_str(": ");
                    self.text.push_str(&json_value(value).to_string());
                }
                self.text.push('}');
            }
            ExportFormat::SqlInsert => {
                self.text.push_str(&insert_literal(
                    self.dialect,
                    &self.table,
                    &self.columns,
                    row,
                ));
                self.text.push_str(";\n");
            }
            ExportFormat::Html => {
                self.text.push_str("<tr>");
                for value in row {
                    let text = match value {
                        Value::Null => String::new(),
                        other => other.text(),
                    };
                    self.text.push_str("<td>");
                    self.text.push_str(&html_field(&text));
                    self.text.push_str("</td>");
                }
                self.text.push_str("</tr>\n");
            }
        }
        self.rows += 1;
    }

    /// How many rows the text holds so far.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The whole text. A JSON array of no rows is empty.
    pub fn finish(mut self) -> String {
        if self.format == ExportFormat::Json {
            match self.rows {
                0 => return "[]\n".to_owned(),
                _ => self.text.push_str("\n]\n"),
            }
        }
        if self.format == ExportFormat::Html {
            if self.text.is_empty() {
                self.text
                    .push_str("<table>\n<thead>\n<tr></tr>\n</thead>\n<tbody>\n");
            }
            self.text.push_str("</tbody>\n</table>\n");
        }
        self.text
    }
}

/// The text of a selection of the grid: the columns and rows that the copy takes, in the
/// format asked for. The names of the columns come first in the formats that have a header.
pub fn format_selection(
    format: ExportFormat,
    dialect: Dialect,
    table: TableRef,
    columns: &[Column],
    rows: &[Vec<Value>],
) -> String {
    let mut exporter = Exporter::new(format, dialect, table);
    exporter.start(columns);
    for row in rows {
        exporter.push(row);
    }
    exporter.finish()
}

/// What a selection of cells holds, for the line under the grid: how many cells it takes,
/// how many of them are not `NULL`, and the sum and average of the numbers among them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SelectionStats {
    pub count: usize,
    pub non_null: usize,
    pub numeric_count: usize,
    pub sum: f64,
    pub avg: f64,
}

/// The statistics of the values that a selection takes. Only a number of a numeric kind
/// counts as a number: an integer, a decimal or a real value. Text that spells a number is
/// text, and a boolean, a date and a binary value are not numbers.
pub fn selection_stats<'a>(values: impl IntoIterator<Item = &'a Value>) -> SelectionStats {
    let mut stats = SelectionStats::default();
    for value in values {
        stats.count += 1;
        if !matches!(value, Value::Null) {
            stats.non_null += 1;
        }
        if let Some(number) = numeric_value(value) {
            stats.numeric_count += 1;
            stats.sum += number;
        }
    }
    if stats.numeric_count > 0 {
        stats.avg = stats.sum / stats.numeric_count as f64;
    }
    stats
}

/// One value as a number, when its kind is numeric and the number is finite.
fn numeric_value(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(integer) => Some(*integer as f64),
        Value::Decimal(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite()),
        Value::Real(real) => real.is_finite().then_some(*real),
        _ => None,
    }
}

/// One field of a comma-separated line: a comma, a quote or a line break puts the field in
/// quotes and a quote inside it is doubled.
pub(crate) fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// One field of a tab-separated line, quoted as a comma-separated one when it holds a tab,
/// a quote or a line break.
pub(crate) fn tsv_field(text: &str) -> String {
    if text.contains(['\t', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// One cell of an HTML table: the markup characters are escaped.
pub(crate) fn html_field(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// One cell of a Markdown table: a pipe is escaped and a line break is a `<br>`.
pub(crate) fn markdown_field(text: &str) -> String {
    text.replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\r', '\n'], "<br>")
}

/// One value as JSON: a number stays a number, a missing value is `null` and a date, a
/// time or a binary value is its text.
fn json_value(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Integer(integer) => Json::from(*integer),
        Value::Decimal(decimal) => decimal
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| Json::from(decimal.clone()), Json::Number),
        Value::Real(real) => serde_json::Number::from_f64(*real)
            .map_or_else(|| Json::from(real.to_string()), Json::Number),
        Value::Boolean(boolean) => Json::from(*boolean),
        other => Json::from(other.text()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnKind;

    fn column(name: &str) -> Column {
        Column {
            name: name.into(),
            type_name: "VARCHAR".into(),
            kind: ColumnKind::Text,
            nullable: true,
            primary_key: false,
        }
    }

    fn columns() -> Vec<Column> {
        vec![column("ID"), column("NAME"), column("NOTE")]
    }

    fn rows() -> Vec<Vec<Value>> {
        vec![
            vec![
                Value::Integer(1),
                Value::Text("Ann, \"A\"".into()),
                Value::Null,
            ],
            vec![
                Value::Integer(2),
                Value::Text("Bob\nline".into()),
                Value::Text("it's".into()),
            ],
        ]
    }

    fn export(format: ExportFormat) -> String {
        let mut exporter = Exporter::new(format, Dialect::H2, TableRef::new("PUBLIC", "OWNERS"));
        exporter.start(&columns());
        for row in rows() {
            exporter.push(&row);
        }
        exporter.finish()
    }

    #[test]
    fn a_csv_quotes_its_commas_quotes_and_line_breaks_and_leaves_null_empty() {
        assert_eq!(
            export(ExportFormat::Csv),
            "ID,NAME,NOTE\n1,\"Ann, \"\"A\"\"\",\n2,\"Bob\nline\",it's\n"
        );
    }

    #[test]
    fn a_json_keeps_the_kinds_and_writes_null() {
        let text = export(ExportFormat::Json);
        let value: Json = serde_json::from_str(&text).expect("the export is JSON");

        assert_eq!(
            value,
            serde_json::json!([
                {"ID": 1, "NAME": "Ann, \"A\"", "NOTE": null},
                {"ID": 2, "NAME": "Bob\nline", "NOTE": "it's"}
            ])
        );
        assert_eq!(
            Exporter::new(ExportFormat::Json, Dialect::H2, TableRef::default()).finish(),
            "[]\n"
        );
    }

    #[test]
    fn insert_statements_escape_the_text_and_name_the_table() {
        let text = export(ExportFormat::SqlInsert);
        assert!(text.contains(
            "INSERT INTO \"PUBLIC\".\"OWNERS\" (\"ID\", \"NAME\", \"NOTE\") \
             VALUES (1, 'Ann, \"A\"', NULL);"
        ));
        assert!(text.contains("VALUES (2, 'Bob\nline', 'it''s');"));
        assert!(text.ends_with(";\n"));
    }

    #[test]
    fn a_my_sql_statements_double_a_backslash() {
        let mut exporter = Exporter::new(
            ExportFormat::SqlInsert,
            Dialect::MySql,
            TableRef::new("", "OWNERS"),
        );
        exporter.start(&columns());
        exporter.push(&[Value::Integer(1), Value::Text("a\\b".into()), Value::Null]);

        assert_eq!(
            exporter.finish(),
            "INSERT INTO `OWNERS` (`ID`, `NAME`, `NOTE`) VALUES (1, 'a\\\\b', NULL);\n"
        );
    }

    #[test]
    fn a_tsv_separates_the_fields_with_tabs_and_quotes_a_tab_or_a_line_break() {
        assert_eq!(
            export(ExportFormat::Tsv),
            "ID\tNAME\tNOTE\n1\t\"Ann, \"\"A\"\"\"\t\n2\t\"Bob\nline\"\tit's\n"
        );
        let mut exporter = Exporter::new(ExportFormat::Tsv, Dialect::H2, TableRef::default());
        exporter.start(&columns());
        exporter.push(&[
            Value::Integer(1),
            Value::Text("a\tb".into()),
            Value::Text("c\"d".into()),
        ]);
        assert_eq!(
            exporter.finish(),
            "ID\tNAME\tNOTE\n1\t\"a\tb\"\t\"c\"\"d\"\n"
        );
    }

    #[test]
    fn a_markdown_table_escapes_pipes_and_keeps_the_lines_in_a_cell() {
        assert_eq!(
            export(ExportFormat::Markdown),
            "| ID | NAME | NOTE |\n\
             | --- | --- | --- |\n\
             | 1 | Ann, \"A\" |  |\n\
             | 2 | Bob<br>line | it's |\n"
        );
        assert_eq!(
            markdown_field("a|b\nc"),
            "a\\|b<br>c",
            "a pipe and a line break stay in one cell"
        );
    }

    #[test]
    fn an_html_export_writes_a_table_with_escaped_names_and_cells() {
        assert_eq!(
            export(ExportFormat::Html),
            "<table>\n\
             <thead>\n\
             <tr><th>ID</th><th>NAME</th><th>NOTE</th></tr>\n\
             </thead>\n\
             <tbody>\n\
             <tr><td>1</td><td>Ann, &quot;A&quot;</td><td></td></tr>\n\
             <tr><td>2</td><td>Bob\nline</td><td>it&#39;s</td></tr>\n\
             </tbody>\n\
             </table>\n"
        );
        assert_eq!(
            html_field("<a href=\"x\" title='y'>&</a>"),
            "&lt;a href=&quot;x&quot; title=&#39;y&#39;&gt;&amp;&lt;/a&gt;"
        );
        let escaped_column = column("A<B>&\"'");
        let mut exporter = Exporter::new(ExportFormat::Html, Dialect::H2, TableRef::default());
        exporter.start(&[escaped_column]);
        assert_eq!(
            exporter.finish(),
            "<table>\n\
             <thead>\n\
             <tr><th>A&lt;B&gt;&amp;&quot;&#39;</th></tr>\n\
             </thead>\n\
             <tbody>\n\
             </tbody>\n\
             </table>\n",
            "a result without rows keeps an empty body"
        );
        assert_eq!(
            Exporter::new(ExportFormat::Html, Dialect::H2, TableRef::default()).finish(),
            "<table>\n\
             <thead>\n\
             <tr></tr>\n\
             </thead>\n\
             <tbody>\n\
             </tbody>\n\
             </table>\n",
            "an exporter that was never given columns still writes a table"
        );
    }

    #[test]
    fn the_html_format_names_its_title_extension_and_place_in_the_list() {
        assert_eq!(ExportFormat::Html.title(), "HTML");
        assert_eq!(ExportFormat::Html.extension(), "html");
        let all = ExportFormat::all();
        assert_eq!(all.len(), 6);
        assert!(all.contains(&ExportFormat::Html));
        assert_eq!(all.last(), Some(&ExportFormat::Html));
    }

    #[test]
    fn a_selection_takes_the_columns_and_the_rows_that_the_copy_names() {
        let columns = vec![column("ID"), column("NAME")];
        let rows = vec![vec![Value::Integer(1), Value::Text("Ann".into())]];
        let table = TableRef::new("PUBLIC", "OWNERS");

        assert_eq!(
            format_selection(
                ExportFormat::Csv,
                Dialect::H2,
                table.clone(),
                &columns,
                &rows
            ),
            "ID,NAME\n1,Ann\n"
        );
        assert_eq!(
            format_selection(
                ExportFormat::Tsv,
                Dialect::H2,
                table.clone(),
                &columns,
                &rows
            ),
            "ID\tNAME\n1\tAnn\n"
        );
        assert_eq!(
            format_selection(
                ExportFormat::Json,
                Dialect::H2,
                table.clone(),
                &columns,
                &rows
            ),
            "[\n{\"ID\": 1, \"NAME\": \"Ann\"}\n]\n"
        );
        assert_eq!(
            format_selection(
                ExportFormat::Markdown,
                Dialect::H2,
                table.clone(),
                &columns,
                &rows
            ),
            "| ID | NAME |\n| --- | --- |\n| 1 | Ann |\n"
        );
        assert_eq!(
            format_selection(
                ExportFormat::Html,
                Dialect::H2,
                table.clone(),
                &columns,
                &rows
            ),
            "<table>\n\
             <thead>\n\
             <tr><th>ID</th><th>NAME</th></tr>\n\
             </thead>\n\
             <tbody>\n\
             <tr><td>1</td><td>Ann</td></tr>\n\
             </tbody>\n\
             </table>\n"
        );
        assert_eq!(
            format_selection(ExportFormat::SqlInsert, Dialect::H2, table, &columns, &rows),
            "INSERT INTO \"PUBLIC\".\"OWNERS\" (\"ID\", \"NAME\") VALUES (1, 'Ann');\n"
        );
    }

    #[test]
    fn the_statistics_of_a_selection_count_the_numbers_of_a_numeric_kind_only() {
        let values = [
            Value::Null,
            Value::Integer(2),
            Value::Decimal("2.5".into()),
            Value::Real(0.5),
            Value::Text("3".into()),
            Value::Boolean(true),
            Value::Date("2024-01-02".into()),
            Value::Decimal("not a number".into()),
        ];
        let stats = selection_stats(values.iter());

        assert_eq!(stats.count, 8);
        assert_eq!(stats.non_null, 7, "every cell but NULL is not null");
        assert_eq!(
            stats.numeric_count, 3,
            "the text and the other kinds are not numbers"
        );
        assert!((stats.sum - 5.).abs() < f64::EPSILON);
        assert!((stats.avg - 5. / 3.).abs() < f64::EPSILON);
    }

    #[test]
    fn a_selection_without_numbers_has_no_sum_and_no_average() {
        let stats = selection_stats([Value::Text("Ann".into()), Value::Null].iter());

        assert_eq!(
            stats,
            SelectionStats {
                count: 2,
                non_null: 1,
                numeric_count: 0,
                sum: 0.,
                avg: 0.,
            }
        );
    }
}
