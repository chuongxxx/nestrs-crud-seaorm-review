//! Bind the parsed search tree using only columns and casts allowed by each SQLx repository.
use sea_orm::sqlx;

/// Append a PostgreSQL predicate to a custom SQLx projection.
///
/// Pass the resolved search condition and a whitelist mapping API fields to
/// trusted static SQL expressions and PostgreSQL types. User values are bound
/// as arguments. Discard the builder on error. For regular SeaORM entities,
/// use the entity service and its metadata instead.
pub fn push_postgres_filter(
    query: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>,
    condition: &serde_json::Value,
    field: impl Fn(&str) -> Option<(&'static str, &'static str)>,
) -> Result<(), &'static str> {
    push_postgres_filter_with(query, condition, field, PostgresFilterOptions::default())
}

/// SQL alias and allowed operators for a resource. Supply only a static,
/// trusted table alias. Defaults retain the original operator set.
#[derive(Debug, Clone, Copy)]
pub struct PostgresFilterOptions {
    pub alias: Option<&'static str>,
    pub starts: bool,
    pub ends: bool,
    pub not_in: bool,
}

impl Default for PostgresFilterOptions {
    fn default() -> Self {
        Self {
            alias: None,
            starts: false,
            ends: false,
            not_in: true,
        }
    }
}

/// Apply resource-specific options to a whitelisted projection.
/// Discard the builder on error.
pub fn push_postgres_filter_with(
    query: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>,
    condition: &serde_json::Value,
    field: impl Fn(&str) -> Option<(&'static str, &'static str)>,
    options: PostgresFilterOptions,
) -> Result<(), &'static str> {
    sql_filter(query, condition, &field, options, 0)
}

fn sql_filter(
    query: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>,
    condition: &serde_json::Value,
    field: &impl Fn(&str) -> Option<(&'static str, &'static str)>,
    options: PostgresFilterOptions,
    depth: u8,
) -> Result<(), &'static str> {
    if depth >= 12 {
        return Err("Filter is too deeply nested");
    }
    let fields = condition.as_object().ok_or("Invalid filter")?;
    query.push("(true");
    for (key, value) in fields {
        query.push(" AND ");
        if matches!(key.as_str(), "$and" | "$or") {
            let group = value.as_array().ok_or("Invalid filter group")?;
            query.push(if key == "$and" { "(true" } else { "(false" });
            for child in group {
                query.push(if key == "$and" { " AND " } else { " OR " });
                sql_filter(query, child, field, options, depth + 1)?;
            }
            query.push(")");
            continue;
        }
        let (column, cast) = field(key).ok_or("Invalid filter field")?;
        if let Some(operators) = value.as_object() {
            query.push("(true");
            for (operator, operand) in operators {
                query.push(" AND ");
                compare_sql_filter(query, options, column, cast, operator, operand)?;
            }
            query.push(")");
        } else {
            compare_sql_filter(query, options, column, cast, "$eq", value)?;
        }
    }
    query.push(")");
    Ok(())
}

fn compare_sql_filter(
    query: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>,
    options: PostgresFilterOptions,
    column: &'static str,
    cast: &'static str,
    operator: &str,
    value: &serde_json::Value,
) -> Result<(), &'static str> {
    if let Some(alias) = options.alias {
        query.push(alias).push(".");
    }
    query.push(column);
    match operator {
        "$eq" if value.is_null() => {
            query.push(" IS NULL");
        }
        "$ne" if value.is_null() => {
            query.push(" IS NOT NULL");
        }
        "$isnull" => {
            query.push(" IS NULL");
        }
        "$notnull" => {
            query.push(" IS NOT NULL");
        }
        "$eq" | "$ne" | "$gt" | "$gte" | "$lt" | "$lte" => {
            let comparison = match operator {
                "$eq" => " = ",
                "$ne" => " <> ",
                "$gt" => " > ",
                "$gte" => " >= ",
                "$lt" => " < ",
                _ => " <= ",
            };
            query
                .push(comparison)
                .push_bind(scalar(value)?)
                .push("::text::")
                .push(cast);
        }
        "$starts" if !options.starts => return Err("Unsupported search operator"),
        "$ends" if !options.ends => return Err("Unsupported search operator"),
        "$notin" if !options.not_in => return Err("Unsupported search operator"),
        "$cont" | "$contL" | "$starts" | "$ends" => {
            let value = value.as_str().ok_or("Expected search text")?;
            let value = value
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            query
                .push(if operator != "$contL" {
                    "::text LIKE "
                } else {
                    "::text ILIKE "
                })
                .push_bind(match operator {
                    "$starts" => format!("{value}%"),
                    "$ends" => format!("%{value}"),
                    _ => format!("%{value}%"),
                });
        }
        "$in" | "$notin" => {
            let values = value
                .as_array()
                .ok_or("Expected filter array")?
                .iter()
                .map(scalar)
                .collect::<Result<Vec<_>, _>>()?;
            query
                .push(if operator == "$in" {
                    " = ANY("
                } else {
                    " <> ALL("
                })
                .push_bind(values)
                .push("::text[]::")
                .push(cast)
                .push("[])");
        }
        _ => return Err("Unsupported search operator"),
    }
    Ok(())
}

fn scalar(value: &serde_json::Value) -> Result<String, &'static str> {
    match value {
        serde_json::Value::String(value) => Ok(value.clone()),
        serde_json::Value::Number(_) | serde_json::Value::Bool(_) => Ok(value.to_string()),
        _ => Err("Expected scalar filter value"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sqlx::{Postgres, QueryBuilder};

    fn allowed(field: &str) -> Option<(&'static str, &'static str)> {
        match field {
            "name" => Some(("r.name", "text")),
            "id" => Some(("r.id", "uuid")),
            _ => None,
        }
    }

    #[test]
    fn compound_predicate_binds_operands_and_respects_existing_arguments() {
        let mut query = QueryBuilder::<Postgres>::new("SELECT * FROM items r WHERE tenant_id = ");
        query.push_bind(5).push(" AND ");
        push_postgres_filter(
            &mut query,
            &json!({
                "$or": [{"name":{"$contL":"O'Brien_100%"}},{"id":{"$in":["a","b"]}}],
                "$and": [{"name":{"$ne":null}},{"name":"value"}]
            }),
            allowed,
        )
        .unwrap();
        let sql = query.sql();
        assert!(sql.contains("ILIKE $2"));
        assert!(sql.contains("ANY($3::text[]::uuid[])"));
        assert!(sql.contains("IS NOT NULL"));
        assert!(sql.contains("= $4::text::text"));
        assert!(!sql.contains("O'Brien"));
    }

    #[test]
    fn rejects_unknown_fields_unsupported_operators_and_excessive_depth() {
        let mut deep = json!({"name":"value"});
        for _ in 0..12 {
            deep = json!({"$and":[deep]});
        }
        for bad in [
            deep,
            json!({"secret":"value"}),
            json!({"id":{"$bad":"value"}}),
            json!({"$or":false}),
            json!({"name":{"$in":4}}),
        ] {
            assert!(push_postgres_filter(&mut QueryBuilder::new(""), &bad, allowed).is_err());
        }
    }

    #[test]
    fn projection_options_preserve_operator_restrictions() {
        let field = |_: &str| Some(("name", "text"));
        let mut sql = QueryBuilder::<Postgres>::new("");
        let condition = json!({"name":{"$starts":"foo","$ends":"bar"}});
        let options = PostgresFilterOptions {
            alias: Some("p"),
            starts: true,
            ends: true,
            not_in: false,
        };
        push_postgres_filter_with(&mut sql, &condition, field, options).unwrap();
        assert!(sql.sql().contains("p.name::text LIKE $1"));
        assert!(sql.sql().contains("p.name::text LIKE $2"));
        assert!(push_postgres_filter(&mut QueryBuilder::new(""), &condition, field).is_err());
        assert!(
            push_postgres_filter_with(
                &mut QueryBuilder::new(""),
                &json!({"name":{"$notin":["foo"]}}),
                field,
                options
            )
            .is_err()
        );
    }
}
