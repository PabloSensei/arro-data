//! The statistics of one column of a result: how many values it holds, how many of them
//! are missing or repeated, its smallest and largest value and the numbers among them.
//!
//! The profile is read from the values the console already has: nothing reaches the
//! database from here. The numbers of a numeric column are summed as `f64`; a text column
//! has no sum and no average, even when its values spell numbers.

use std::cmp::Ordering;
use std::collections::HashMap;

use crate::protocol::Value;
use crate::schema::{Column, ColumnKind, ResultSet};

/// How many values [`ColumnProfile::top_values`] keeps.
pub const TOP_VALUES: usize = 8;

/// One value of a column and how often it appears.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValueFrequency {
    /// The text the grid shows for the value; a missing value is `NULL`.
    pub display: String,
    /// Whether the value is `NULL`, as opposed to the text `NULL`.
    pub is_null: bool,
    pub count: usize,
    /// The share of all rows of the column, `NULL` included.
    pub percent: f32,
}

/// What one column of a result holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnProfile {
    pub column_name: String,
    pub type_name: String,
    pub total_rows: usize,
    pub non_null_count: usize,
    pub null_count: usize,
    /// How many different values are not `NULL`.
    pub distinct_count: usize,
    /// The smallest value: numeric for a numeric column and lexicographic otherwise.
    pub min_value: Option<String>,
    /// The largest value, by the same rule as [`ColumnProfile::min_value`].
    pub max_value: Option<String>,
    /// The sum of the numeric values; `None` for a column that is not numeric.
    pub numeric_sum: Option<f64>,
    /// The average of the numeric values; `None` for a column that is not numeric.
    pub numeric_avg: Option<f64>,
    /// The most frequent values, at most [`TOP_VALUES`], the most frequent first and by
    /// their text when two counts are equal.
    pub top_values: Vec<ValueFrequency>,
}

/// The profile of `column` over `values`, in the order the result has them.
pub fn compute_column_stats(column: &Column, values: &[&Value]) -> ColumnProfile {
    let total_rows = values.len();
    let mut null_count = 0usize;
    let mut counts: HashMap<(String, bool), usize> = HashMap::new();
    let mut texts: Vec<String> = Vec::new();
    let mut numeric: Vec<(f64, String)> = Vec::new();

    for value in values {
        let is_null = matches!(value, Value::Null);
        if is_null {
            null_count += 1;
        }
        let text = value.text();
        *counts.entry((text.clone(), is_null)).or_insert(0) += 1;
        if is_null {
            continue;
        }
        texts.push(text.clone());
        if let Some(number) = numeric_value(column.kind, value) {
            numeric.push((number, text));
        }
    }

    let non_null_count = total_rows - null_count;
    let (min_value, max_value) = match numeric_bounds(column.kind, &numeric, &texts) {
        Some((min, max)) => (Some(min.to_owned()), Some(max.to_owned())),
        None => (None, None),
    };
    let (numeric_sum, numeric_avg) = if numeric.is_empty() {
        (None, None)
    } else {
        let sum: f64 = numeric.iter().map(|(number, _)| number).sum();
        (Some(sum), Some(sum / numeric.len() as f64))
    };

    let mut top_values: Vec<ValueFrequency> = counts
        .into_iter()
        .map(|((display, is_null), count)| ValueFrequency {
            display,
            is_null,
            count,
            percent: percent_of(count, total_rows),
        })
        .collect();
    top_values.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.display.cmp(&right.display))
            .then_with(|| left.is_null.cmp(&right.is_null))
    });
    top_values.truncate(TOP_VALUES);

    ColumnProfile {
        column_name: column.name.clone(),
        type_name: column.type_name.clone(),
        total_rows,
        non_null_count,
        null_count,
        distinct_count: texts
            .iter()
            .map(String::as_str)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        min_value,
        max_value,
        numeric_sum,
        numeric_avg,
        top_values,
    }
}

/// The profile of the column at `column_index` of `result`, or `None` when the result has
/// no such column. A row shorter than the column reads as `NULL`.
pub fn compute_column_stats_from_result(
    result: &ResultSet,
    column_index: usize,
) -> Option<ColumnProfile> {
    let column = result.columns.get(column_index)?;
    let null = Value::Null;
    let values: Vec<&Value> = result
        .rows
        .iter()
        .map(|row| row.get(column_index).unwrap_or(&null))
        .collect();
    Some(compute_column_stats(column, &values))
}

/// A text report of the profile, for the clipboard.
pub fn format_stats_summary(profile: &ColumnProfile) -> String {
    let mut lines = Vec::new();
    lines.push(if profile.type_name.is_empty() {
        format!("Column: {}", profile.column_name)
    } else {
        format!("Column: {} ({})", profile.column_name, profile.type_name)
    });
    lines.push(format!("Total rows: {}", profile.total_rows));
    lines.push(format!("Non-null: {}", profile.non_null_count));
    lines.push(format!("Null: {}", profile.null_count));
    lines.push(format!("Distinct: {}", profile.distinct_count));
    lines.push(format!(
        "Min: {}",
        profile.min_value.as_deref().unwrap_or("-")
    ));
    lines.push(format!(
        "Max: {}",
        profile.max_value.as_deref().unwrap_or("-")
    ));
    lines.push(format!(
        "Sum: {}",
        profile
            .numeric_sum
            .map(number_text)
            .unwrap_or_else(|| "-".to_owned())
    ));
    lines.push(format!(
        "Avg: {}",
        profile
            .numeric_avg
            .map(number_text)
            .unwrap_or_else(|| "-".to_owned())
    ));
    lines.push("Top values:".to_owned());
    if profile.top_values.is_empty() {
        lines.push("  (none)".to_owned());
    }
    for value in &profile.top_values {
        lines.push(format!(
            "  {}: {} ({:.1}%)",
            value.display, value.count, value.percent
        ));
    }
    lines.join("\n")
}

/// The sum of a numeric value, when the kind of the column is numeric and the value is a
/// finite number. Text that spells a number is text and is not summed.
fn numeric_value(kind: ColumnKind, value: &Value) -> Option<f64> {
    if !matches!(
        kind,
        ColumnKind::Integer | ColumnKind::Decimal | ColumnKind::Number
    ) {
        return None;
    }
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

/// The smallest and the largest value: by their numbers for a numeric column, by their
/// text otherwise. A numeric column whose values do not parse falls back to the text.
fn numeric_bounds<'a>(
    kind: ColumnKind,
    numeric: &'a [(f64, String)],
    texts: &'a [String],
) -> Option<(&'a str, &'a str)> {
    let numeric_kind = matches!(
        kind,
        ColumnKind::Integer | ColumnKind::Decimal | ColumnKind::Number
    );
    if numeric_kind && !numeric.is_empty() {
        let min = numeric
            .iter()
            .min_by(|left, right| compare(left.0, right.0))?;
        let max = numeric
            .iter()
            .max_by(|left, right| compare(left.0, right.0))?;
        return Some((&min.1, &max.1));
    }
    let min = texts.iter().min()?;
    let max = texts.iter().max()?;
    Some((min.as_str(), max.as_str()))
}

fn compare(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right).unwrap_or(Ordering::Equal)
}

fn percent_of(count: usize, total: usize) -> f32 {
    if total == 0 {
        0.
    } else {
        count as f32 / total as f32 * 100.
    }
}

/// One number without a long tail of binary digits: a whole number as is, the rest with at
/// most six decimals and no trailing zeros.
fn number_text(number: f64) -> String {
    if number.fract() == 0. && number.abs() < 1e15 {
        return format!("{}", number as i64);
    }
    let text = format!("{number:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnKind;

    fn column(name: &str, kind: ColumnKind) -> Column {
        Column {
            name: name.into(),
            type_name: match kind {
                ColumnKind::Integer => "INTEGER",
                ColumnKind::Decimal => "NUMERIC(10,2)",
                ColumnKind::Text => "VARCHAR(40)",
                _ => "OTHER",
            }
            .into(),
            kind,
            nullable: true,
            primary_key: false,
        }
    }

    fn refs(values: &[Value]) -> Vec<&Value> {
        values.iter().collect()
    }

    #[test]
    fn a_column_of_nulls_has_one_value_and_no_numbers() {
        let values = [Value::Null, Value::Null, Value::Null];
        let profile = compute_column_stats(&column("NOTE", ColumnKind::Text), &refs(&values));

        assert_eq!(profile.total_rows, 3);
        assert_eq!(profile.non_null_count, 0);
        assert_eq!(profile.null_count, 3);
        assert_eq!(profile.distinct_count, 0);
        assert_eq!(profile.min_value, None);
        assert_eq!(profile.max_value, None);
        assert_eq!(profile.numeric_sum, None);
        assert_eq!(profile.numeric_avg, None);
        assert_eq!(
            profile.top_values,
            vec![ValueFrequency {
                display: "NULL".into(),
                is_null: true,
                count: 3,
                percent: 100.,
            }]
        );
    }

    #[test]
    fn an_integer_column_sums_averages_and_finds_its_bounds_by_number() {
        let values = [
            Value::Integer(10),
            Value::Integer(2),
            Value::Integer(30),
            Value::Null,
        ];
        let profile = compute_column_stats(&column("ID", ColumnKind::Integer), &refs(&values));

        assert_eq!(profile.total_rows, 4);
        assert_eq!(profile.non_null_count, 3);
        assert_eq!(profile.null_count, 1);
        assert_eq!(profile.distinct_count, 3);
        assert_eq!(profile.min_value.as_deref(), Some("2"));
        assert_eq!(profile.max_value.as_deref(), Some("30"));
        assert_eq!(profile.numeric_sum, Some(42.));
        assert_eq!(profile.numeric_avg, Some(14.));
        let display: Vec<&str> = profile
            .top_values
            .iter()
            .map(|value| value.display.as_str())
            .collect();
        assert_eq!(
            display,
            vec!["10", "2", "30", "NULL"],
            "equal counts follow the text of the value"
        );
    }

    #[test]
    fn a_decimal_column_parses_its_exact_text_for_the_sum() {
        let values = [
            Value::Decimal("2.5".into()),
            Value::Decimal("1.5".into()),
            Value::Decimal("n/a".into()),
            Value::Null,
        ];
        let profile = compute_column_stats(&column("PRICE", ColumnKind::Decimal), &refs(&values));

        assert_eq!(profile.non_null_count, 3);
        assert_eq!(profile.distinct_count, 3);
        assert_eq!(profile.min_value.as_deref(), Some("1.5"));
        assert_eq!(profile.max_value.as_deref(), Some("2.5"));
        assert_eq!(profile.numeric_sum, Some(4.));
        assert_eq!(profile.numeric_avg, Some(2.));
    }

    #[test]
    fn a_text_column_compares_its_values_as_text_and_has_no_sum() {
        let values = [
            Value::Text("beta".into()),
            Value::Text("alpha".into()),
            Value::Text("2".into()),
            Value::Null,
        ];
        let profile = compute_column_stats(&column("NAME", ColumnKind::Text), &refs(&values));

        assert_eq!(profile.distinct_count, 3);
        assert_eq!(profile.min_value.as_deref(), Some("2"));
        assert_eq!(profile.max_value.as_deref(), Some("beta"));
        assert_eq!(profile.numeric_sum, None);
        assert_eq!(profile.numeric_avg, None);
    }

    #[test]
    fn the_top_values_keep_the_eight_most_frequent_in_order() {
        let mut values = vec![
            Value::Text("a".into()),
            Value::Text("a".into()),
            Value::Text("a".into()),
            Value::Text("b".into()),
            Value::Text("b".into()),
            Value::Text("c".into()),
            Value::Text("c".into()),
        ];
        for letter in ["d", "e", "f", "g", "h", "i", "j"] {
            values.push(Value::Text(letter.into()));
        }
        // Fourteen values: a three times, b and c twice, the rest once.
        let profile = compute_column_stats(&column("TAG", ColumnKind::Text), &refs(&values));

        assert_eq!(profile.top_values.len(), TOP_VALUES);
        let counts: Vec<usize> = profile.top_values.iter().map(|value| value.count).collect();
        assert_eq!(counts, vec![3, 2, 2, 1, 1, 1, 1, 1]);
        let display: Vec<&str> = profile
            .top_values
            .iter()
            .map(|value| value.display.as_str())
            .collect();
        assert_eq!(display, vec!["a", "b", "c", "d", "e", "f", "g", "h"]);
        assert!((profile.top_values[0].percent - 300. / 14.).abs() < 0.01);
    }

    #[test]
    fn the_text_null_stays_apart_from_a_missing_value() {
        let values = [Value::Text("NULL".into()), Value::Null];
        let profile = compute_column_stats(&column("NOTE", ColumnKind::Text), &refs(&values));

        assert_eq!(profile.distinct_count, 1, "only the text counts as a value");
        assert_eq!(profile.top_values.len(), 2);
        assert!(!profile.top_values[0].is_null, "the text sorts first");
        assert_eq!(profile.top_values[0].display, "NULL");
        assert!(profile.top_values[1].is_null);
    }

    #[test]
    fn a_result_without_columns_has_no_profile_and_one_without_rows_has_zeroes() {
        let empty = ResultSet::default();
        assert_eq!(compute_column_stats_from_result(&empty, 0), None);

        let result = ResultSet {
            columns: vec![column("ID", ColumnKind::Integer)],
            rows: Vec::new(),
            update_count: None,
            truncated: false,
        };
        let profile = compute_column_stats_from_result(&result, 0).expect("the column exists");
        assert_eq!(profile.total_rows, 0);
        assert_eq!(profile.null_count, 0);
        assert_eq!(profile.distinct_count, 0);
        assert!(profile.top_values.is_empty());
        assert_eq!(profile.min_value, None);
        assert_eq!(profile.max_value, None);
        assert_eq!(profile.numeric_sum, None);
        assert_eq!(compute_column_stats_from_result(&result, 1), None);
    }

    #[test]
    fn the_result_profile_reads_the_column_it_names() {
        let result = ResultSet {
            columns: vec![
                column("ID", ColumnKind::Integer),
                column("NAME", ColumnKind::Text),
            ],
            rows: vec![
                vec![Value::Integer(1), Value::Text("Ann".into())],
                vec![Value::Integer(2), Value::Text("Bob".into())],
                vec![Value::Integer(3), Value::Text("Ann".into())],
            ],
            update_count: None,
            truncated: false,
        };
        let profile = compute_column_stats_from_result(&result, 1).expect("the column exists");

        assert_eq!(profile.column_name, "NAME");
        assert_eq!(profile.type_name, "VARCHAR(40)");
        assert_eq!(profile.total_rows, 3);
        assert_eq!(profile.distinct_count, 2);
        assert_eq!(profile.top_values[0].display, "Ann");
        assert_eq!(profile.top_values[0].count, 2);
    }

    #[test]
    fn the_summary_names_the_column_and_lists_the_top_values() {
        let values = [Value::Integer(10), Value::Integer(10), Value::Null];
        let profile = compute_column_stats(&column("ID", ColumnKind::Integer), &refs(&values));
        let summary = format_stats_summary(&profile);

        assert!(summary.starts_with("Column: ID (INTEGER)\n"), "{summary}");
        assert!(summary.contains("\nTotal rows: 3\n"), "{summary}");
        assert!(summary.contains("\nNon-null: 2\n"), "{summary}");
        assert!(summary.contains("\nNull: 1\n"), "{summary}");
        assert!(summary.contains("\nDistinct: 1\n"), "{summary}");
        assert!(summary.contains("\nMin: 10\n"), "{summary}");
        assert!(summary.contains("\nMax: 10\n"), "{summary}");
        assert!(summary.contains("\nSum: 20\n"), "{summary}");
        assert!(summary.contains("\nAvg: 10\n"), "{summary}");
        assert!(summary.contains("\nTop values:\n"), "{summary}");
        assert!(summary.contains("\n  10: 2 (66.7%)\n"), "{summary}");
        assert!(summary.contains("\n  NULL: 1 (33.3%)"), "{summary}");
    }

    #[test]
    fn the_summary_of_an_empty_profile_says_there_are_no_values() {
        let summary = format_stats_summary(&ColumnProfile::default());

        assert!(summary.contains("Min: -\n"), "{summary}");
        assert!(summary.contains("Sum: -\n"), "{summary}");
        assert!(summary.contains("Top values:\n  (none)"), "{summary}");
    }
}
