//! The chart of a result grid: the categories of one column and the numbers of another, as
//! the Chart view of DataGrip draws them.
//!
//! Nothing here draws: [`chart_data`] turns the rows of a result into bars, skipping the
//! values that are not numbers and the rows without a category, and keeps the first
//! [`CHART_MAX_BARS`] bars so a wide result still opens at once.

use crate::protocol::Value;
use crate::schema::Column;

/// How many bars a chart draws of a result.
pub const CHART_MAX_BARS: usize = 40;

/// The bars of a chart: one category and one number each, with the largest number for the
/// width of the bars.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartData {
    pub categories: Vec<String>,
    pub values: Vec<f64>,
    /// The largest absolute number of the bars; zero when every bar is zero.
    pub max_absolute: f64,
    /// The rows that held no number in the value column.
    pub skipped: usize,
    /// The result held more rows than the chart draws.
    pub truncated: bool,
}

impl ChartData {
    /// Whether the chart has a bar to draw.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// How wide the bar of a value is, from zero to one, against the largest bar.
    pub fn fraction(&self, value: f64) -> f32 {
        if self.max_absolute <= 0.0 {
            return 0.0;
        }
        (value.abs() / self.max_absolute).min(1.0) as f32
    }
}

/// The number a cell holds, when it is a number: a number value or a text that reads as one.
pub fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(integer) => Some(*integer as f64),
        Value::Real(real) if real.is_finite() => Some(*real),
        Value::Decimal(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite()),
        Value::Text(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite()),
        _ => None,
    }
}

/// The columns a chart may draw as the value of a bar: the columns that hold at least one
/// number in the rows.
pub fn numeric_columns(columns: &[Column], rows: &[Vec<Value>]) -> Vec<usize> {
    columns
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            rows.iter()
                .any(|row| row.get(*index).and_then(number_of).is_some())
        })
        .map(|(index, _)| index)
        .collect()
}

/// The bars of a chart: `value` is the column of the numbers and `category` the column of
/// the labels; `None` labels a bar by its row number.
pub fn chart_data(rows: &[Vec<Value>], category: Option<usize>, value: usize) -> ChartData {
    let mut data = ChartData::default();
    for (index, row) in rows.iter().enumerate() {
        let Some(number) = row.get(value).and_then(number_of) else {
            data.skipped += 1;
            continue;
        };
        if data.values.len() >= CHART_MAX_BARS {
            data.truncated = true;
            break;
        }
        let label = match category.and_then(|column| row.get(column)) {
            Some(cell) if !matches!(cell, Value::Null) => {
                let text = cell.text();
                if text.chars().count() > 28 {
                    let cut: String = text.chars().take(27).collect();
                    format!("{cut}…")
                } else {
                    text
                }
            }
            _ => format!("{}", index + 1),
        };
        data.values.push(number);
        data.categories.push(label);
        data.max_absolute = data.max_absolute.max(number.abs());
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnKind;

    fn column(name: &str) -> Column {
        Column {
            name: name.into(),
            type_name: "TEXT".into(),
            kind: ColumnKind::Text,
            nullable: true,
            primary_key: false,
        }
    }

    fn columns() -> Vec<Column> {
        vec![column("NAME"), column("AGE")]
    }

    #[test]
    fn the_bars_of_a_chart_are_the_numbers_of_the_value_column() {
        let rows = vec![
            vec![Value::Text("Ann".into()), Value::Integer(30)],
            vec![Value::Text("Bob".into()), Value::Real(40.5)],
            vec![Value::Text("Cid".into()), Value::Null],
        ];
        let data = chart_data(&rows, Some(0), 1);
        assert_eq!(data.categories, vec!["Ann".to_owned(), "Bob".to_owned()]);
        assert_eq!(data.values, vec![30.0, 40.5]);
        assert_eq!(data.max_absolute, 40.5);
        assert_eq!(data.skipped, 1);
        assert!(!data.truncated);
        assert!((data.fraction(40.5) - 1.0).abs() < f32::EPSILON);
        assert!((data.fraction(20.25) - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn a_chart_without_a_category_column_labels_its_bars_by_row() {
        let rows = vec![
            vec![Value::Text("Ann".into()), Value::Integer(30)],
            vec![Value::Text("Bob".into()), Value::Integer(40)],
        ];
        let data = chart_data(&rows, None, 1);
        assert_eq!(data.categories, vec!["1".to_owned(), "2".to_owned()]);
    }

    #[test]
    fn a_wide_result_draws_the_first_bars_and_says_it_is_truncated() {
        let rows: Vec<Vec<Value>> = (0..CHART_MAX_BARS + 5)
            .map(|index| {
                vec![
                    Value::Text(format!("row {index}")),
                    Value::Integer(index as i64 + 1),
                ]
            })
            .collect();
        let data = chart_data(&rows, Some(0), 1);
        assert_eq!(data.categories.len(), CHART_MAX_BARS);
        assert!(data.truncated, "the rest of the rows are left out");
    }

    #[test]
    fn only_columns_with_a_number_are_offered_as_the_value() {
        let rows = vec![
            vec![Value::Text("Ann".into()), Value::Null],
            vec![Value::Text("Bob".into()), Value::Integer(40)],
        ];
        assert_eq!(numeric_columns(&columns(), &rows), vec![1]);
    }
}
