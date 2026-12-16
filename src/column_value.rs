use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime};
use sea_orm::{ColumnTrait, ColumnType, Value};
use serde_json::Value as JsonValue;

use crate::{SeaOrmCrudError, SeaOrmCrudResult};

pub(crate) fn column_value<C: ColumnTrait>(
    column: C,
    value: &JsonValue,
) -> SeaOrmCrudResult<Value> {
    let definition = column.def();
    let column_type = definition.get_column_type();
    let text = value.as_str();
    let numeric_text = value.as_number().map(ToString::to_string);
    let number = text.or(numeric_text.as_deref());
    let date_time = || {
        text.and_then(|text| {
            NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f")
                .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f"))
                .or_else(|_| DateTime::parse_from_rfc3339(text).map(|time| time.naive_utc()))
                .ok()
        })
    };

    let result = match column_type {
        ColumnType::TinyInteger => Value::TinyInt(number.and_then(|v| v.parse().ok())),
        ColumnType::SmallInteger => Value::SmallInt(number.and_then(|v| v.parse().ok())),
        ColumnType::Integer => Value::Int(number.and_then(|v| v.parse().ok())),
        ColumnType::BigInteger => Value::BigInt(number.and_then(|v| v.parse().ok())),
        ColumnType::TinyUnsigned => Value::TinyUnsigned(number.and_then(|v| v.parse().ok())),
        ColumnType::SmallUnsigned => Value::SmallUnsigned(number.and_then(|v| v.parse().ok())),
        ColumnType::Unsigned => Value::Unsigned(number.and_then(|v| v.parse().ok())),
        ColumnType::BigUnsigned => Value::BigUnsigned(number.and_then(|v| v.parse().ok())),
        ColumnType::Float => Value::Float(
            number
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| v.is_finite()),
        ),
        ColumnType::Double => Value::Double(
            number
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite()),
        ),
        ColumnType::Decimal(_) => Value::Decimal(number.and_then(|v| v.parse().ok()).map(Box::new)),
        ColumnType::Boolean => Value::Bool(
            value
                .as_bool()
                .or_else(|| text.and_then(|v| v.parse().ok())),
        ),
        ColumnType::Date => Value::ChronoDate(
            text.and_then(|v| NaiveDate::parse_from_str(v, "%Y-%m-%d").ok())
                .map(Box::new),
        ),
        ColumnType::Time => Value::ChronoTime(
            text.and_then(|v| NaiveTime::parse_from_str(v, "%H:%M:%S%.f").ok())
                .map(Box::new),
        ),
        ColumnType::DateTime | ColumnType::Timestamp => {
            Value::ChronoDateTime(date_time().map(Box::new))
        }
        ColumnType::TimestampWithTimeZone => Value::ChronoDateTimeWithTimeZone(
            text.and_then(|v| DateTime::parse_from_rfc3339(v).ok())
                .map(Box::new),
        ),
        ColumnType::Uuid => Value::Uuid(
            text.and_then(|v| uuid::Uuid::parse_str(v).ok())
                .map(Box::new),
        ),
        ColumnType::Json | ColumnType::JsonBinary => {
            Value::Json((!value.is_null()).then(|| Box::new(value.clone())))
        }
        _ => Value::String(text.map(|v| Box::new(v.to_owned()))),
    };
    if result == result.as_null() && !value.is_null() {
        return Err(SeaOrmCrudError::BadRequest(format!(
            "Invalid value for column '{}'",
            column.as_str()
        )));
    }
    Ok(result)
}
