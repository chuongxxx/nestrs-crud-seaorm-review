//! Source: src/typeorm-crud.service.ts.
//!
//! This module keeps the upstream service shape while translating TypeORM
//! repository/query-builder calls to SeaORM entity APIs.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use crud_request::{
    ParamsOptions, ParsedRequestParams, QueryFilter, QueryJoin, QuerySort, QuerySortOperator,
};
use indexmap::IndexMap;
use regex::Regex;
use sea_orm::sea_query::{Alias, Expr, Func};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, Condition, ConnectionTrait, DatabaseBackend,
    DatabaseConnection, DatabaseTransaction, DbErr, EntityTrait, Iden, IdenStatic, IntoActiveModel,
    Iterable, JoinType, ModelTrait, PaginatorTrait, PrimaryKeyToColumn,
    QueryFilter as SeaQueryFilter, QueryOrder, QuerySelect, QueryTrait, RelationDef, Select,
    TransactionTrait, TryIntoModel, Value,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::column_value::column_value;

pub type SeaOrmCrudResult<T> = Result<T, SeaOrmCrudError>;

#[derive(Debug, thiserror::Error)]
pub enum SeaOrmCrudError {
    #[error("Bad Request: {0}")]
    BadRequest(String),
    #[error("{0} not found")]
    NotFound(String),
    #[error(transparent)]
    Db(#[from] DbErr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CrudRequest {
    pub parsed: ParsedRequestParams,
    pub options: CrudRequestOptions,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CrudRequestOptions {
    pub query: QueryOptions,
    pub routes: RoutesOptions,
    pub params: ParamsOptions,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueryOptions {
    pub allow: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    pub persist: Option<Vec<String>>,
    pub join: JoinOptions,
    pub sort: Vec<QuerySort>,
    pub limit: Option<usize>,
    pub max_limit: Option<usize>,
    pub cache: Option<Option<usize>>,
    pub always_paginate: bool,
    pub soft_delete: bool,
}

pub type JoinOptions = IndexMap<String, JoinOption>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JoinOption {
    pub alias: Option<String>,
    pub allow: Option<Vec<String>>,
    pub eager: bool,
    pub exclude: Option<Vec<String>>,
    pub persist: Option<Vec<String>>,
    pub select: Option<bool>,
    pub required: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoutesOptions {
    pub create_one_base: CreateOneRouteOptions,
    pub update_one_base: UpdateOneRouteOptions,
    pub replace_one_base: ReplaceOneRouteOptions,
    pub delete_one_base: DeleteOneRouteOptions,
    pub recover_one_base: RecoverOneRouteOptions,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreateOneRouteOptions {
    pub return_shallow: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateOneRouteOptions {
    pub allow_params_override: bool,
    pub return_shallow: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplaceOneRouteOptions {
    pub allow_params_override: bool,
    pub return_shallow: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeleteOneRouteOptions {
    pub return_deleted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoverOneRouteOptions {
    pub return_recovered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateManyDto<T> {
    pub bulk: Vec<T>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetManyDefaultResponse<T> {
    pub data: Vec<T>,
    pub count: usize,
    pub total: usize,
    pub page: usize,
    #[serde(rename = "pageCount")]
    pub page_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GetManyResult<T> {
    Page(GetManyDefaultResponse<T>),
    Data(Vec<T>),
}

#[derive(Debug, Clone)]
pub struct SeaOrmCrudColumn<C> {
    pub property_name: String,
    pub database_name: String,
    pub column: C,
}

impl<C> SeaOrmCrudColumn<C> {
    pub fn new(
        property_name: impl Into<String>,
        database_name: impl Into<String>,
        column: C,
    ) -> Self {
        Self {
            property_name: property_name.into(),
            database_name: database_name.into(),
            column,
        }
    }
}

#[derive(Clone)]
pub struct SeaOrmCrudRelation {
    pub alias: Option<String>,
    pub nested: bool,
    pub name: String,
    pub path: String,
    pub relation: Arc<dyn Fn() -> RelationDef + Send + Sync>,
    pub columns: Vec<String>,
    pub primary_columns: Vec<String>,
}

impl SeaOrmCrudRelation {
    pub fn new<F>(
        name: impl Into<String>,
        relation: F,
        columns: Vec<String>,
        primary_columns: Vec<String>,
    ) -> Self
    where
        F: Fn() -> RelationDef + Send + Sync + 'static,
    {
        let name = name.into();
        Self {
            alias: None,
            nested: name.contains('.'),
            path: name.clone(),
            name,
            relation: Arc::new(relation),
            columns,
            primary_columns,
        }
    }

    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.alias = Some(alias.into());
        self
    }
}

impl fmt::Debug for SeaOrmCrudRelation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeaOrmCrudRelation")
            .field("alias", &self.alias)
            .field("nested", &self.nested)
            .field("name", &self.name)
            .field("path", &self.path)
            .field("columns", &self.columns)
            .field("primary_columns", &self.primary_columns)
            .finish()
    }
}

#[derive(Clone)]
pub struct IAllowedRelation {
    pub alias: Option<String>,
    pub nested: bool,
    pub name: String,
    pub path: String,
    pub relation: Arc<dyn Fn() -> RelationDef + Send + Sync>,
    pub columns: Vec<String>,
    pub primary_columns: Vec<String>,
    pub allowed_columns: Vec<String>,
}

impl fmt::Debug for IAllowedRelation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IAllowedRelation")
            .field("alias", &self.alias)
            .field("nested", &self.nested)
            .field("name", &self.name)
            .field("path", &self.path)
            .field("columns", &self.columns)
            .field("primary_columns", &self.primary_columns)
            .field("allowed_columns", &self.allowed_columns)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct SeaOrmCrudMetadata<E>
where
    E: EntityTrait,
{
    pub alias: String,
    pub db_name: DatabaseBackend,
    pub columns: Vec<SeaOrmCrudColumn<E::Column>>,
    pub primary_columns: Vec<SeaOrmCrudColumn<E::Column>>,
    pub soft_delete_column: Option<E::Column>,
    pub soft_delete_value: Option<Value>,
    pub relations: IndexMap<String, SeaOrmCrudRelation>,
}

impl<E> SeaOrmCrudMetadata<E>
where
    E: EntityTrait,
    E::Column: ColumnTrait + Clone + 'static,
    E::PrimaryKey: PrimaryKeyToColumn<Column = E::Column> + Iterable,
{
    pub fn from_entity(alias: impl Into<String>, db_name: DatabaseBackend) -> Self {
        let columns = E::Column::iter()
            .map(|column| {
                let name = column.to_string();
                SeaOrmCrudColumn::new(name.clone(), name, column)
            })
            .collect::<Vec<_>>();

        let primary_columns = E::PrimaryKey::iter()
            .map(|primary| {
                let column = primary.into_column();
                let name = column.to_string();
                SeaOrmCrudColumn::new(name.clone(), name, column)
            })
            .collect::<Vec<_>>();

        Self {
            alias: alias.into(),
            db_name,
            columns,
            primary_columns,
            soft_delete_column: None,
            soft_delete_value: None,
            relations: IndexMap::new(),
        }
    }

    pub fn with_column_alias(mut self, field: impl Into<String>, column: E::Column) -> Self {
        let field = field.into();
        if !self.columns.iter().any(|one| one.property_name == field) {
            self.columns.push(SeaOrmCrudColumn::new(
                field.clone(),
                column.to_string(),
                column,
            ));
        }
        self
    }

    pub fn with_soft_delete(mut self, column: E::Column, deleted_value: Value) -> Self {
        self.soft_delete_column = Some(column);
        self.soft_delete_value = Some(deleted_value);
        self
    }

    pub fn with_relation(mut self, field: impl Into<String>, relation: SeaOrmCrudRelation) -> Self {
        self.relations.insert(field.into(), relation);
        self
    }

    pub fn column_for_field(&self, field: &str) -> Option<E::Column> {
        let direct = field
            .strip_prefix(&self.alias)
            .and_then(|field| field.strip_prefix('.'))
            .unwrap_or(field);
        self.columns
            .iter()
            .find(|one| one.property_name == field || one.property_name == direct)
            .map(|one| one.column)
    }

    pub fn database_name_for_field(&self, field: &str) -> Option<&str> {
        let direct = field
            .strip_prefix(&self.alias)
            .and_then(|field| field.strip_prefix('.'))
            .unwrap_or(field);
        self.columns
            .iter()
            .find(|one| one.property_name == field || one.property_name == direct)
            .map(|one| one.database_name.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct SeaOrmCrudQuery<E>
where
    E: EntityTrait,
{
    pub select: Select<E>,
    pub unpaged: Select<E>,
    pub take: Option<u64>,
    pub skip: Option<u64>,
}

pub struct SeaOrmCrudService<E, C = DatabaseConnection>
where
    E: EntityTrait,
{
    db: C,
    metadata: SeaOrmCrudMetadata<E>,
    timestamp_deletes: bool,
    sql_injection_regex: Vec<Regex>,
}

impl<E, C> SeaOrmCrudService<E, C>
where
    C: ConnectionTrait + TransactionTrait,
    E: EntityTrait,
    E::Model: Clone + IntoActiveModel<E::ActiveModel> + ModelTrait<Entity = E> + Send + Sync,
    E::ActiveModel: ActiveModelTrait<Entity = E> + Clone + Send + TryIntoModel<E::Model>,
    E::Column: ColumnTrait + Clone + Send + Sync + 'static,
    E::PrimaryKey: PrimaryKeyToColumn<Column = E::Column> + Iterable,
{
    pub fn new(db: C, metadata: SeaOrmCrudMetadata<E>) -> Self {
        Self {
            db,
            metadata,
            timestamp_deletes: false,
            sql_injection_regex: vec![
                Regex::new(r"(?i)(%27)|(')|(--)|(%23)|(#)").expect("valid SQL injection regex"),
                Regex::new(r"(?i)((%3D)|(=))[^\n]*((%27)|(')|(--)|(%3B)|(;))")
                    .expect("valid SQL injection regex"),
                Regex::new(r"(?i)\w*((%27)|('))((%6F)|o|(%4F))((%72)|r|(%52))")
                    .expect("valid SQL injection regex"),
                Regex::new(r"(?i)((%27)|('))union").expect("valid SQL injection regex"),
            ],
        }
    }

    /// Use the current UTC instant for each soft delete. The column must be a
    /// nullable DateTimeWithTimeZone. Reads and recovery only need its typed null.
    pub fn with_soft_delete_timestamp(mut self, column: E::Column) -> Self {
        self.metadata.soft_delete_column = Some(column);
        self.metadata.soft_delete_value = Some(None::<chrono::DateTime<chrono::FixedOffset>>.into());
        self.timestamp_deletes = true;
        self
    }

    pub fn db(&self) -> &C {
        &self.db
    }

    pub fn metadata(&self) -> &SeaOrmCrudMetadata<E> {
        &self.metadata
    }

    pub fn alias(&self) -> &str {
        &self.metadata.alias
    }

    pub async fn find_one_by_condition(
        &self,
        condition: Condition,
    ) -> SeaOrmCrudResult<Option<E::Model>> {
        Ok(E::find().filter(condition).one(&self.db).await?)
    }

    pub async fn find_by_condition(&self, condition: Condition) -> SeaOrmCrudResult<Vec<E::Model>> {
        Ok(E::find().filter(condition).all(&self.db).await?)
    }

    pub async fn find_all(&self) -> SeaOrmCrudResult<Vec<E::Model>> {
        Ok(E::find().all(&self.db).await?)
    }

    pub async fn exists_by_condition(&self, condition: Condition) -> SeaOrmCrudResult<bool> {
        Ok(E::find().filter(condition).one(&self.db).await?.is_some())
    }

    pub async fn base_create_one(&self, dto: E::ActiveModel) -> SeaOrmCrudResult<E::Model> {
        Ok(dto.insert(&self.db).await?)
    }

    pub async fn base_create_many(
        &self,
        bulk: Vec<E::ActiveModel>,
    ) -> SeaOrmCrudResult<Vec<E::Model>> {
        if bulk.is_empty() {
            return Ok(Vec::new());
        }
        let transaction = self.db.begin().await?;
        let mut saved = Vec::with_capacity(bulk.len());
        for dto in bulk {
            saved.push(dto.insert(&transaction).await?);
        }
        transaction.commit().await?;
        Ok(saved)
    }

    pub async fn update_by_condition(
        &self,
        condition: Condition,
        dto: E::ActiveModel,
    ) -> SeaOrmCrudResult<bool> {
        let result = E::update_many()
            .set(dto)
            .filter(condition)
            .exec(&self.db)
            .await?;
        Ok(result.rows_affected > 0)
    }

    pub async fn delete_by_condition(&self, condition: Condition) -> SeaOrmCrudResult<bool> {
        let result = E::delete_many().filter(condition).exec(&self.db).await?;
        Ok(result.rows_affected > 0)
    }

    /// Set the configured deletion marker without removing matching rows.
    pub async fn soft_delete(&self, condition: Condition) -> SeaOrmCrudResult<bool> {
        let (column, marker) = self.deletion_marker()?;
        let mut patch = E::ActiveModel::default();
        Self::set_column(&mut patch, column, marker)?;
        self.update_by_condition(Condition::all().add(condition).add(column.is_null()), patch).await
    }

    /// Each model contributes an AND group of all of its primary key columns.
    pub async fn soft_remove(&self, models: &[E::Model]) -> SeaOrmCrudResult<bool> {
        if models.is_empty() || self.metadata.primary_columns.is_empty() {
            return Ok(false);
        }
        let mut condition = Condition::any();
        for model in models {
            let mut key = Condition::all();
            for primary in &self.metadata.primary_columns {
                key = key.add(ColumnTrait::eq(&primary.column, model.get(primary.column)));
            }
            condition = condition.add(key);
        }
        self.soft_delete(condition).await
    }

    pub async fn get_many(&self, req: &CrudRequest) -> SeaOrmCrudResult<GetManyResult<E::Model>> {
        let builder = self
            .create_builder(&req.parsed, &req.options, true, false)
            .await?;
        self.do_get_many(builder, &req.parsed, &req.options).await
    }

    pub async fn get_one(&self, req: &CrudRequest) -> SeaOrmCrudResult<E::Model> {
        self.get_one_or_fail(req, false, false).await
    }

    pub async fn get_many_json(
        &self,
        req: &CrudRequest,
    ) -> SeaOrmCrudResult<GetManyResult<JsonValue>> {
        let builder = self
            .create_builder(&req.parsed, &req.options, true, false)
            .await?;
        let rows = builder.select.into_json().all(&self.db).await?;
        let data = self
            .project_rows(&rows, &req.parsed, &req.options.query)
            .await?;
        if self.decide_pagination(&req.parsed, &req.options) {
            let total = builder.unpaged.count(&self.db).await? as usize;
            let limit = builder.take.unwrap_or(total as u64) as usize;
            let offset = builder.skip.unwrap_or(0) as usize;
            Ok(GetManyResult::Page(page_info(data, total, limit, offset)))
        } else {
            Ok(GetManyResult::Data(data))
        }
    }

    pub async fn get_one_json(&self, req: &CrudRequest) -> SeaOrmCrudResult<JsonValue> {
        let select = self
            .create_builder(&req.parsed, &req.options, false, false)
            .await?
            .select;
        let row = select
            .into_json()
            .one(&self.db)
            .await?
            .ok_or_else(|| self.not_found())?;
        self.project_rows(&[row], &req.parsed, &req.options.query)
            .await?
            .pop()
            .ok_or_else(|| self.not_found())
    }

    pub fn create_active_model(
        &self,
        values: &JsonMap<String, JsonValue>,
    ) -> SeaOrmCrudResult<E::ActiveModel> {
        self.apply_json_object(E::ActiveModel::default(), values)
    }

    fn project(
        &self,
        row: &JsonValue,
        query: &ParsedRequestParams,
        options: &QueryOptions,
    ) -> SeaOrmCrudResult<JsonValue> {
        let mut projected = JsonMap::new();
        for name in self.get_select(query, options) {
            let field = name
                .strip_prefix(self.alias())
                .and_then(|field| field.strip_prefix('.'))
                .unwrap_or(&name);
            let column = self
                .metadata
                .database_name_for_field(field)
                .ok_or_else(|| SeaOrmCrudError::BadRequest(format!("Invalid column '{field}'")))?;
            if let Some(value) = row.get(column) {
                projected.insert(field.to_owned(), value.clone());
            }
        }
        Ok(JsonValue::Object(projected))
    }

    async fn project_rows(
        &self,
        rows: &[JsonValue],
        parsed: &ParsedRequestParams,
        options: &QueryOptions,
    ) -> SeaOrmCrudResult<Vec<JsonValue>> {
        let mut projected = rows
            .iter()
            .map(|row| self.project(row, parsed, options))
            .collect::<SeaOrmCrudResult<Vec<_>>>()?;
        if rows.is_empty() || self.metadata.primary_columns.is_empty() {
            return Ok(projected);
        }
        for (field, option) in &options.join {
            let requested = parsed.join.iter().find(|join| join.field == *field);
            if (requested.is_none() && !option.eager)
                || option.select == Some(false)
                || field.contains('.')
            {
                continue;
            }
            let relation = self.get_relation_metadata(field, option).ok_or_else(|| {
                SeaOrmCrudError::BadRequest(format!("Missing relation metadata for '{field}'"))
            })?;
            let columns = relation
                .allowed_columns
                .iter()
                .filter(|column| {
                    requested
                        .and_then(|join| join.select.as_ref())
                        .is_none_or(|selected| selected.contains(column))
                })
                .chain(option.persist.iter().flatten())
                .chain(&relation.primary_columns)
                .filter(|column| relation.columns.contains(column))
                .collect::<indexmap::IndexSet<_>>();
            let relation_def = (relation.relation)();
            let many = matches!(relation_def.rel_type, sea_orm::RelationType::HasMany);
            let related_alias = Alias::new("crud_related");
            let mut select = E::find().select_only().join_as(
                JoinType::InnerJoin,
                relation_def,
                related_alias.clone(),
            );
            let mut key_aliases = Vec::new();
            for (index, column) in self.metadata.primary_columns.iter().enumerate() {
                let alias = format!("crud_root_key_{index}");
                select = select.column_as(column.column, alias.as_str());
                key_aliases.push(alias);
            }
            for (index, column) in columns.iter().enumerate() {
                select = select.expr_as(
                    Expr::col((related_alias.clone(), Alias::new(column.as_str()))),
                    format!("crud_field_{index}"),
                );
            }
            for key in &relation.primary_columns {
                select = select.order_by_asc(Expr::col((related_alias.clone(), Alias::new(key))));
            }

            let keys = rows
                .iter()
                .map(|row| {
                    self.metadata
                        .primary_columns
                        .iter()
                        .map(|column| row[&column.database_name].clone())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            let mut related = std::collections::HashMap::<String, Vec<JsonValue>>::new();
            for chunk in keys.chunks(256) {
                let mut group = Condition::any();
                for key in chunk {
                    let mut condition = Condition::all();
                    for (column, value) in self.metadata.primary_columns.iter().zip(key) {
                        condition = condition.add(ColumnTrait::eq(
                            &column.column.clone(),
                            column_value(column.column, value)?,
                        ));
                    }
                    group = group.add(condition);
                }
                for row in select
                    .clone()
                    .filter(group)
                    .into_json()
                    .all(&self.db)
                    .await?
                {
                    let key = JsonValue::Array(
                        key_aliases.iter().map(|alias| row[alias].clone()).collect(),
                    )
                    .to_string();
                    let relation = columns
                        .iter()
                        .enumerate()
                        .map(|(index, name)| {
                            ((*name).clone(), row[format!("crud_field_{index}")].clone())
                        })
                        .collect::<JsonMap<_, _>>();
                    related
                        .entry(key)
                        .or_default()
                        .push(JsonValue::Object(relation));
                }
            }
            for (row, key) in projected.iter_mut().zip(keys) {
                let matches = related
                    .remove(&JsonValue::Array(key).to_string())
                    .unwrap_or_default();
                row[field] = if many {
                    JsonValue::Array(matches)
                } else {
                    matches.into_iter().next().unwrap_or(JsonValue::Null)
                };
            }
        }
        Ok(projected)
    }

    pub async fn create_one(
        &self,
        req: &CrudRequest,
        dto: E::ActiveModel,
    ) -> SeaOrmCrudResult<E::Model> {
        let entity = self.prepare_entity_before_save(dto, &req.parsed, false)?;
        let saved = entity.insert(&self.db).await?;

        if req.options.routes.create_one_base.return_shallow {
            Ok(saved)
        } else {
            self.reload_by_primary_or_return(saved, &req.options).await
        }
    }

    pub async fn create_many(
        &self,
        req: &CrudRequest,
        dto: CreateManyDto<E::ActiveModel>,
    ) -> SeaOrmCrudResult<Vec<E::Model>> {
        if dto.bulk.is_empty() {
            return Err(SeaOrmCrudError::BadRequest(
                "Empty data. Nothing to save.".to_owned(),
            ));
        }

        let bulk = dto
            .bulk
            .into_iter()
            .map(|entity| self.prepare_entity_before_save(entity, &req.parsed, false))
            .collect::<SeaOrmCrudResult<Vec<_>>>()?;
        self.base_create_many(bulk).await
    }

    pub async fn update_one(
        &self,
        req: &CrudRequest,
        dto: E::ActiveModel,
    ) -> SeaOrmCrudResult<E::Model> {
        let route = &req.options.routes.update_one_base;
        let transaction = self.db.begin().await?;
        let found = self
            .find_for_write(req, &transaction, false)
            .await?
            .ok_or_else(|| self.not_found())?;
        let active = self.merge_active_model(found.clone().into_active_model(), dto);
        let active =
            self.apply_params_and_auth(active, &req.parsed, route.allow_params_override)?;
        self.validate_primary_key(&found, &active)?;
        let updated = active.update(&transaction).await?;
        transaction.commit().await?;

        if route.return_shallow {
            Ok(updated)
        } else {
            self.reload_by_primary_or_return(updated, &req.options)
                .await
        }
    }

    pub async fn recover_one(&self, req: &CrudRequest) -> SeaOrmCrudResult<E::Model> {
        let (column, marker) = self.soft_delete_config()?;
        let transaction = self.db.begin().await?;
        let found = self
            .find_for_write(req, &transaction, true)
            .await?
            .ok_or_else(|| self.not_found())?;
        let mut active = found.into_active_model();
        Self::set_column(&mut active, column, marker.as_null())?;
        let recovered = active.update(&transaction).await?;
        transaction.commit().await?;
        Ok(recovered)
    }

    pub async fn replace_one(
        &self,
        req: &CrudRequest,
        dto: E::ActiveModel,
    ) -> SeaOrmCrudResult<E::Model> {
        let route = &req.options.routes.replace_one_base;
        let transaction = self.db.begin().await?;
        let found = self.find_for_write(req, &transaction, false).await?;
        let replaced = if let Some(found) = found {
            let active = self.merge_active_model(found.clone().into_active_model(), dto);
            let active =
                self.apply_params_and_auth(active, &req.parsed, route.allow_params_override)?;
            self.validate_primary_key(&found, &active)?;
            active.update(&transaction).await?
        } else {
            let mut active = E::ActiveModel::default();
            if route.allow_params_override {
                active = self.apply_params(active, &req.parsed)?;
            }
            let active = self.merge_active_model(active, dto);
            let active =
                self.apply_params_and_auth(active, &req.parsed, route.allow_params_override)?;
            active.insert(&transaction).await?
        };
        transaction.commit().await?;

        if route.return_shallow {
            Ok(replaced)
        } else {
            self.reload_by_primary_or_return(replaced, &req.options)
                .await
        }
    }

    pub async fn delete_one(&self, req: &CrudRequest) -> SeaOrmCrudResult<Option<E::Model>> {
        let return_deleted = req.options.routes.delete_one_base.return_deleted;
        let transaction = self.db.begin().await?;
        let found = self
            .find_for_write(req, &transaction, false)
            .await?
            .ok_or_else(|| self.not_found())?;
        let to_return = return_deleted.then(|| found.clone());

        if req.options.query.soft_delete {
            let (column, value) = self.deletion_marker()?;
            let mut active = found.into_active_model();
            Self::set_column(&mut active, column, value)?;
            active.update(&transaction).await?;
        } else {
            found.delete(&transaction).await?;
        }

        transaction.commit().await?;

        Ok(to_return)
    }

    pub fn get_param_filters(&self, parsed: &ParsedRequestParams) -> IndexMap<String, JsonValue> {
        let mut filters = IndexMap::new();
        for filter in &parsed.paramsFilter {
            if let Some(value) = &filter.value {
                filters.insert(filter.field.clone(), value.clone());
            }
        }
        filters
    }

    pub async fn create_builder(
        &self,
        parsed: &ParsedRequestParams,
        options: &CrudRequestOptions,
        many: bool,
        with_deleted: bool,
    ) -> SeaOrmCrudResult<SeaOrmCrudQuery<E>> {
        let mut select = E::find();
        let mut unpaged = E::find();

        let base_condition = self.request_condition(parsed, options, with_deleted)?;
        if let Some(condition) = base_condition {
            select = select.filter(condition.clone());
            unpaged = unpaged.filter(condition);
        }

        if self.apply_joins(&mut select, &mut unpaged, parsed, &options.query)? {
            select = select.distinct();
            unpaged = unpaged.distinct();
        }

        if many {
            let sort_by = self.get_sort(parsed, &options.query)?;
            for sort in &sort_by {
                let column = self.column_for_field(&sort.field)?;
                select = match sort.order {
                    QuerySortOperator::ASC => select.order_by_asc(column),
                    QuerySortOperator::DESC => select.order_by_desc(column),
                };
            }
            for key in &self.metadata.primary_columns {
                if !sort_by.iter().any(|sort| {
                    self.metadata.database_name_for_field(&sort.field) == Some(&key.database_name)
                }) {
                    select = select.order_by_asc(key.column);
                }
            }

            if let Some(take) = self.get_take(parsed, &options.query) {
                select = select.limit(take);
            }

            if let Some(skip) = self.get_skip(parsed, self.get_take(parsed, &options.query)) {
                select = select.offset(skip);
            }
        }

        Ok(SeaOrmCrudQuery {
            select,
            unpaged,
            take: self.get_take(parsed, &options.query),
            skip: self.get_skip(parsed, self.get_take(parsed, &options.query)),
        })
    }

    pub async fn do_get_many(
        &self,
        builder: SeaOrmCrudQuery<E>,
        query: &ParsedRequestParams,
        options: &CrudRequestOptions,
    ) -> SeaOrmCrudResult<GetManyResult<E::Model>> {
        if self.decide_pagination(query, options) {
            let total = builder.unpaged.count(&self.db).await? as usize;
            let data = builder.select.all(&self.db).await?;
            let limit = builder.take.unwrap_or(total as u64) as usize;
            let offset = builder.skip.unwrap_or(0) as usize;
            Ok(GetManyResult::Page(
                self.create_page_info(data, total, limit, offset),
            ))
        } else {
            Ok(GetManyResult::Data(builder.select.all(&self.db).await?))
        }
    }

    pub fn create_page_info(
        &self,
        data: Vec<E::Model>,
        total: usize,
        limit: usize,
        offset: usize,
    ) -> GetManyDefaultResponse<E::Model> {
        page_info(data, total, limit, offset)
    }

    pub fn decide_pagination(
        &self,
        parsed: &ParsedRequestParams,
        options: &CrudRequestOptions,
    ) -> bool {
        options.query.always_paginate
            || ((finite_number(parsed.page) || finite_number(parsed.offset))
                && self.get_take(parsed, &options.query).is_some())
    }

    pub fn get_take(&self, query: &ParsedRequestParams, options: &QueryOptions) -> Option<u64> {
        let requested = query
            .limit
            .and_then(f64_to_u64)
            .or(options.limit.map(|v| v as u64));
        match (requested, options.max_limit.map(|v| v as u64)) {
            (Some(value), Some(max)) => Some(value.min(max)),
            (Some(value), None) => Some(value),
            (None, Some(max)) => Some(max),
            (None, None) => None,
        }
    }

    pub fn get_skip(&self, query: &ParsedRequestParams, take: Option<u64>) -> Option<u64> {
        if let (Some(page), Some(take)) = (query.page.and_then(f64_to_u64), take) {
            page.checked_sub(1).map(|page| page.saturating_mul(take))
        } else {
            query.offset.and_then(f64_to_u64)
        }
    }

    pub fn get_primary_params(&self, options: &CrudRequestOptions) -> Vec<String> {
        options
            .params
            .iter()
            .filter_map(|(name, option)| {
                if option.primary.unwrap_or(false) && !option.disabled.unwrap_or(false) {
                    Some(option.field.clone().unwrap_or_else(|| name.clone()))
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn get_allowed_columns(&self, columns: &[String], options: &QueryOptions) -> Vec<String> {
        if options.exclude.as_ref().is_none_or(Vec::is_empty)
            && options.allow.as_ref().is_none_or(Vec::is_empty)
        {
            return columns.to_vec();
        }

        columns
            .iter()
            .filter(|column| {
                options
                    .exclude
                    .as_ref()
                    .is_none_or(|exclude| !exclude.iter().any(|one| one == *column))
                    && options
                        .allow
                        .as_ref()
                        .is_none_or(|allow| allow.iter().any(|one| one == *column))
            })
            .cloned()
            .collect()
    }

    pub fn get_select(&self, query: &ParsedRequestParams, options: &QueryOptions) -> Vec<String> {
        let entity_columns = self
            .metadata
            .columns
            .iter()
            .map(|one| one.property_name.clone())
            .collect::<Vec<_>>();
        let allowed = self.get_allowed_columns(&entity_columns, options);
        let columns = if query.fields.is_empty() {
            allowed
        } else {
            query
                .fields
                .iter()
                .filter(|field| allowed.iter().any(|column| column == *field))
                .cloned()
                .collect()
        };
        let mut select = Vec::new();
        let mut seen = HashSet::new();
        for column in options
            .persist
            .iter()
            .flatten()
            .chain(columns.iter())
            .chain(
                self.metadata
                    .primary_columns
                    .iter()
                    .map(|one| &one.property_name),
            )
        {
            if seen.insert(column.clone()) {
                select.push(format!("{}.{}", self.alias(), column));
            }
        }
        select
    }

    pub fn get_relation_metadata(
        &self,
        field: &str,
        options: &JoinOption,
    ) -> Option<IAllowedRelation> {
        let relation = self
            .metadata
            .relations
            .get(field)
            .or_else(|| {
                self.metadata
                    .relations
                    .values()
                    .find(|one| one.alias.as_deref() == Some(field))
            })?
            .clone();

        let pseudo_query_options = QueryOptions {
            allow: options.allow.clone(),
            exclude: options.exclude.clone(),
            ..QueryOptions::default()
        };
        let allowed_columns = self.get_allowed_columns(&relation.columns, &pseudo_query_options);

        Some(IAllowedRelation {
            alias: options.alias.clone().or(relation.alias),
            nested: relation.nested,
            name: relation.name,
            path: relation.path,
            relation: relation.relation,
            columns: relation.columns,
            primary_columns: relation.primary_columns,
            allowed_columns,
        })
    }

    fn request_condition(
        &self,
        parsed: &ParsedRequestParams,
        options: &CrudRequestOptions,
        with_deleted: bool,
    ) -> SeaOrmCrudResult<Option<Condition>> {
        let mut condition = Condition::all();
        let mut has_condition = false;

        if let Some(search) = parsed.resolved_search()
            && let Some(search_condition) = self.search_to_condition(&search, SConditionKey::And)?
        {
            condition = condition.add(search_condition);
            has_condition = true;
        }

        for filter in &parsed.paramsFilter {
            condition = condition.add(self.map_operators_to_query(filter)?);
            has_condition = true;
        }

        // A configured tombstone column hides deleted rows by default, as
        // TypeORM does for @DeleteDateColumn. The route option controls soft
        // writes and whether clients can opt in, not default visibility.
        let include_deleted =
            with_deleted || (options.query.soft_delete && parsed.includeDeleted == Some(1.0));
        if !include_deleted {
            let column = if options.query.soft_delete {
                Some(self.soft_delete_config()?.0)
            } else {
                self.metadata.soft_delete_column
            };
            if let Some(column) = column {
                condition = condition.add(column.is_null());
                has_condition = true;
            }
        }

        Ok(has_condition.then_some(condition))
    }

    fn apply_joins(
        &self,
        select: &mut Select<E>,
        unpaged: &mut Select<E>,
        parsed: &ParsedRequestParams,
        options: &QueryOptions,
    ) -> SeaOrmCrudResult<bool> {
        let mut eager_joins = HashSet::new();
        let mut joined = false;

        for (field, join_option) in &options.join {
            if join_option.eager {
                let cond = parsed
                    .join
                    .iter()
                    .find(|join| join.field == *field)
                    .cloned()
                    .unwrap_or(QueryJoin {
                        field: field.clone(),
                        select: None,
                    });
                joined |= self.set_join(&cond, &options.join, select, unpaged)?;
                eager_joins.insert(field.clone());
            }
        }

        for join in &parsed.join {
            if !eager_joins.contains(&join.field) {
                joined |= self.set_join(join, &options.join, select, unpaged)?;
            }
        }

        Ok(joined)
    }

    fn set_join(
        &self,
        cond: &QueryJoin,
        join_options: &JoinOptions,
        select: &mut Select<E>,
        unpaged: &mut Select<E>,
    ) -> SeaOrmCrudResult<bool> {
        let Some(options) = join_options.get(&cond.field) else {
            return Ok(false);
        };
        let Some(allowed_relation) = self.get_relation_metadata(&cond.field, options) else {
            return Err(SeaOrmCrudError::BadRequest(format!(
                "Missing relation metadata for '{}'",
                cond.field
            )));
        };
        let join_type = if options.required {
            JoinType::InnerJoin
        } else {
            JoinType::LeftJoin
        };

        *select = select
            .clone()
            .join(join_type, (allowed_relation.relation)());
        *unpaged = unpaged
            .clone()
            .join(join_type, (allowed_relation.relation)());
        Ok(true)
    }

    fn search_to_condition(
        &self,
        search: &JsonValue,
        condition_key: SConditionKey,
    ) -> SeaOrmCrudResult<Option<Condition>> {
        let object = search.as_object().ok_or_else(|| {
            SeaOrmCrudError::BadRequest("Invalid search condition. Object expected".to_owned())
        })?;
        if object.is_empty() {
            return Ok(None);
        }

        let mut condition = match condition_key {
            SConditionKey::And => Condition::all(),
            SConditionKey::Or => Condition::any(),
        };
        let mut added = false;

        for (field, value) in object {
            match field.as_str() {
                "$and" => {
                    if value.as_array().is_none_or(|items| items.is_empty()) {
                        return Err(SeaOrmCrudError::BadRequest(
                            "Invalid $and condition. Non-empty array expected".to_owned(),
                        ));
                    }
                    if let Some(items) = value.as_array() {
                        let mut group = Condition::all();
                        let mut group_added = false;
                        for item in items {
                            if let Some(item_condition) =
                                self.search_to_condition(item, SConditionKey::And)?
                            {
                                group = group.add(item_condition);
                                group_added = true;
                            }
                        }
                        if group_added {
                            condition = condition.add(group);
                            added = true;
                        }
                    }
                }
                "$or" => {
                    if value.as_array().is_none_or(|items| items.is_empty()) {
                        return Err(SeaOrmCrudError::BadRequest(
                            "Invalid $or condition. Non-empty array expected".to_owned(),
                        ));
                    }
                    if let Some(items) = value.as_array() {
                        let mut group = Condition::any();
                        let mut group_added = false;
                        for item in items {
                            if let Some(item_condition) =
                                self.search_to_condition(item, SConditionKey::Or)?
                            {
                                group = group.add(item_condition);
                                group_added = true;
                            }
                        }
                        if group_added {
                            condition = condition.add(group);
                            added = true;
                        }
                    }
                }
                _ => {
                    if let Some(field_condition) =
                        self.search_field_to_condition(field, value, condition_key)?
                    {
                        condition = condition.add(field_condition);
                        added = true;
                    }
                }
            }
        }

        Ok(added.then_some(condition))
    }

    fn search_field_to_condition(
        &self,
        field: &str,
        value: &JsonValue,
        condition_key: SConditionKey,
    ) -> SeaOrmCrudResult<Option<Condition>> {
        let Some(object) = value.as_object() else {
            return Ok(Some(Condition::all().add(self.query_filter_expr(
                field,
                "$eq",
                Some(value),
            )?)));
        };
        if object.is_empty() {
            return Ok(None);
        }

        let mut condition = match condition_key {
            SConditionKey::And => Condition::all(),
            SConditionKey::Or => Condition::any(),
        };
        let mut added = false;

        for (operator, operator_value) in object {
            if operator == "$or" {
                if let Some(or_object) = operator_value.as_object() {
                    let mut group = Condition::any();
                    for (or_operator, or_value) in or_object {
                        group = group.add(self.query_filter_expr(
                            field,
                            or_operator,
                            Some(or_value),
                        )?);
                    }
                    condition = condition.add(group);
                    added = true;
                }
            } else {
                condition =
                    condition.add(self.query_filter_expr(field, operator, Some(operator_value))?);
                added = true;
            }
        }

        Ok(added.then_some(condition))
    }

    fn query_filter_expr(
        &self,
        field: &str,
        operator: &str,
        value: Option<&JsonValue>,
    ) -> SeaOrmCrudResult<sea_orm::sea_query::SimpleExpr> {
        let filter = QueryFilter {
            field: field.to_owned(),
            operator: operator.to_owned(),
            value: value.cloned(),
        };
        self.map_operators_to_query(&filter)
    }

    fn map_operators_to_query(
        &self,
        cond: &QueryFilter,
    ) -> SeaOrmCrudResult<sea_orm::sea_query::SimpleExpr> {
        let column = self.column_for_field(&cond.field)?;
        let operator = normalize_operator(&cond.operator);
        let raw_value = cond.value.as_ref();
        let case_insensitive = operator.ends_with('L');
        let field = Expr::col(column.as_column_ref());
        let field = if case_insensitive {
            Expr::expr(Func::lower(field))
        } else {
            field
        };
        let typed = |value: &JsonValue| {
            column_value(column, value).map(|value| {
                if case_insensitive {
                    lower_sea_value(value)
                } else {
                    value
                }
            })
        };
        let scalar = || {
            raw_value
                .ok_or_else(|| invalid_filter_value(&cond.field))
                .and_then(typed)
        };
        let values = |length| {
            json_array_values(raw_value, &cond.field, length)?
                .iter()
                .map(typed)
                .collect::<SeaOrmCrudResult<Vec<_>>>()
        };
        let pattern = || {
            json_scalar_text(raw_value, &cond.field).map(|value| {
                if case_insensitive {
                    value.to_lowercase()
                } else {
                    value
                }
            })
        };

        let expr = match operator.trim_end_matches('L') {
            "$eq" if raw_value.is_none_or(JsonValue::is_null) => field.is_null(),
            "$ne" if raw_value.is_none_or(JsonValue::is_null) => field.is_not_null(),
            "$eq" => field.eq(scalar()?),
            "$ne" => field.ne(scalar()?),
            "$gt" => field.gt(scalar()?),
            "$lt" => field.lt(scalar()?),
            "$gte" => field.gte(scalar()?),
            "$lte" => field.lte(scalar()?),
            "$starts" => field.like(format!("{}%", pattern()?)),
            "$ends" => field.like(format!("%{}", pattern()?)),
            "$cont" => field.like(format!("%{}%", pattern()?)),
            "$excl" => field.not_like(format!("%{}%", pattern()?)),
            "$in" => field.is_in(values(None)?),
            "$notin" => field.is_not_in(values(None)?),
            "$isnull" => field.is_null(),
            "$notnull" => field.is_not_null(),
            "$between" => {
                let values = values(Some(2))?;
                field.between(values[0].clone(), values[1].clone())
            }
            _ => {
                return Err(SeaOrmCrudError::BadRequest(format!(
                    "Invalid filter operator '{operator}'"
                )));
            }
        };

        Ok(expr)
    }

    fn get_sort(
        &self,
        query: &ParsedRequestParams,
        options: &QueryOptions,
    ) -> SeaOrmCrudResult<Vec<QuerySort>> {
        let sort = if query.sort.is_empty() {
            options.sort.clone()
        } else {
            query.sort.clone()
        };

        for item in &sort {
            self.check_sql_injection(&item.field)?;
            self.column_for_field(&item.field)?;
        }

        Ok(sort)
    }

    fn column_for_field(&self, field: &str) -> SeaOrmCrudResult<E::Column> {
        self.check_sql_injection(field)?;
        self.metadata
            .column_for_field(field)
            .ok_or_else(|| SeaOrmCrudError::BadRequest(format!("Invalid column '{}'", field)))
    }

    fn prepare_entity_before_save(
        &self,
        dto: E::ActiveModel,
        parsed: &ParsedRequestParams,
        allow_params_override: bool,
    ) -> SeaOrmCrudResult<E::ActiveModel> {
        if !self.active_model_has_values(&dto) {
            return Err(SeaOrmCrudError::BadRequest(
                "Empty data. Nothing to save.".to_owned(),
            ));
        }
        self.apply_params_and_auth(dto, parsed, allow_params_override)
    }

    fn active_model_has_values(&self, active: &E::ActiveModel) -> bool {
        self.metadata
            .columns
            .iter()
            .any(|column| !matches!(active.get(column.column), ActiveValue::NotSet))
    }

    fn merge_active_model(
        &self,
        mut base: E::ActiveModel,
        mut overlay: E::ActiveModel,
    ) -> E::ActiveModel {
        for column in &self.metadata.columns {
            match overlay.take(column.column) {
                ActiveValue::Set(value) | ActiveValue::Unchanged(value) => {
                    base.set(column.column, value);
                }
                ActiveValue::NotSet => {}
            }
        }
        base
    }

    fn apply_params_and_auth(
        &self,
        mut active: E::ActiveModel,
        parsed: &ParsedRequestParams,
        allow_params_override: bool,
    ) -> SeaOrmCrudResult<E::ActiveModel> {
        if !allow_params_override {
            active = self.apply_params(active, parsed)?;
        }

        if let Some(JsonValue::Object(auth)) = &parsed.authPersist {
            active = self.apply_json_object(active, auth)?;
        }

        Ok(active)
    }

    fn apply_params(
        &self,
        mut active: E::ActiveModel,
        parsed: &ParsedRequestParams,
    ) -> SeaOrmCrudResult<E::ActiveModel> {
        for filter in &parsed.paramsFilter {
            if let Some(value) = &filter.value {
                let column = self.column_for_field(&filter.field)?;
                Self::set_column(&mut active, column, column_value(column, value)?)?;
            }
        }
        Ok(active)
    }

    fn apply_json_object(
        &self,
        mut active: E::ActiveModel,
        values: &JsonMap<String, JsonValue>,
    ) -> SeaOrmCrudResult<E::ActiveModel> {
        for (field, value) in values {
            let column = self.column_for_field(field)?;
            Self::set_column(&mut active, column, column_value(column, value)?)?;
        }
        Ok(active)
    }

    fn set_column(
        active: &mut E::ActiveModel,
        column: E::Column,
        value: Value,
    ) -> SeaOrmCrudResult<()> {
        let name = column.as_str().to_owned();
        active
            .try_set(column, value)
            .map_err(|_| invalid_filter_value(&name))
    }

    fn deletion_marker(&self) -> SeaOrmCrudResult<(E::Column, Value)> {
        let (column, value) = self.soft_delete_config()?;
        if self.timestamp_deletes {
            let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now());
            return Ok((column, now.fixed_offset().into()));
        }
        Ok((column, value))
    }

    fn soft_delete_config(&self) -> SeaOrmCrudResult<(E::Column, Value)> {
        self.metadata
            .soft_delete_column
            .zip(self.metadata.soft_delete_value.clone())
            .ok_or_else(|| {
                SeaOrmCrudError::BadRequest(
                    "SeaORM soft delete column and marker are required".to_owned(),
                )
            })
    }

    fn not_found(&self) -> SeaOrmCrudError {
        SeaOrmCrudError::NotFound(self.alias().to_owned())
    }

    async fn find_for_write(
        &self,
        req: &CrudRequest,
        transaction: &DatabaseTransaction,
        with_deleted: bool,
    ) -> SeaOrmCrudResult<Option<E::Model>> {
        for field in self.get_primary_params(&req.options) {
            if !req.parsed.paramsFilter.iter().any(|filter| {
                filter.field == field && filter.value.as_ref().is_some_and(|value| !value.is_null())
            }) {
                return Err(SeaOrmCrudError::BadRequest(format!(
                    "Missing primary parameter '{field}'"
                )));
            }
        }
        let search = req
            .parsed
            .resolved_search()
            .map(|search| self.search_to_condition(&search, SConditionKey::And))
            .transpose()?
            .flatten();
        if req.parsed.paramsFilter.is_empty() && search.is_none() {
            return Err(SeaOrmCrudError::BadRequest(
                "A record filter is required for this write".to_owned(),
            ));
        }
        let condition = self.request_condition(&req.parsed, &req.options, with_deleted)?;
        let mut select = E::find();
        if let Some(condition) = condition {
            select = select.filter(condition);
        }
        let has_required_join = req.options.query.join.iter().any(|(field, option)| {
            option.required
                && (option.eager || req.parsed.join.iter().any(|join| &join.field == field))
        });
        if has_required_join {
            let columns = self
                .metadata
                .primary_columns
                .iter()
                .map(|column| column.column)
                .collect::<Vec<_>>();
            let matched = self
                .create_builder(&req.parsed, &req.options, false, with_deleted)
                .await?
                .select
                .select_only()
                .columns(columns.clone())
                .into_query();
            let key = match columns.as_slice() {
                [] => {
                    return Err(SeaOrmCrudError::BadRequest(
                        "A primary key is required for joined writes".to_owned(),
                    ));
                }
                [column] => Expr::col(column.as_column_ref()),
                _ => Expr::tuple(
                    columns
                        .iter()
                        .map(|column| Expr::col(column.as_column_ref()).into()),
                ),
            };
            select = select.filter(key.in_subquery(matched));
        }
        if transaction.get_database_backend() != DatabaseBackend::Sqlite {
            select = select.lock_exclusive();
        }
        Ok(select.one(transaction).await?)
    }

    fn validate_primary_key(
        &self,
        found: &E::Model,
        active: &E::ActiveModel,
    ) -> SeaOrmCrudResult<()> {
        for key in &self.metadata.primary_columns {
            if let ActiveValue::Set(value) = active.get(key.column)
                && value != found.get(key.column)
            {
                return Err(SeaOrmCrudError::BadRequest(
                    "Primary key cannot be updated".to_owned(),
                ));
            }
        }
        Ok(())
    }

    async fn get_one_or_fail(
        &self,
        req: &CrudRequest,
        shallow: bool,
        with_deleted: bool,
    ) -> SeaOrmCrudResult<E::Model> {
        self.get_one_optional(req, shallow, with_deleted)
            .await?
            .ok_or_else(|| SeaOrmCrudError::NotFound(self.alias().to_owned()))
    }

    async fn get_one_optional(
        &self,
        req: &CrudRequest,
        shallow: bool,
        with_deleted: bool,
    ) -> SeaOrmCrudResult<Option<E::Model>> {
        if shallow {
            let mut select = E::find();
            if let Some(condition) =
                self.request_condition(&req.parsed, &req.options, with_deleted)?
            {
                select = select.filter(condition);
            }
            Ok(select.one(&self.db).await?)
        } else {
            let builder = self
                .create_builder(&req.parsed, &req.options, true, with_deleted)
                .await?;
            Ok(builder.select.one(&self.db).await?)
        }
    }

    async fn reload_by_primary_or_return(
        &self,
        model: E::Model,
        options: &CrudRequestOptions,
    ) -> SeaOrmCrudResult<E::Model> {
        let mut condition = Condition::all();
        let mut has_primary = false;

        let configured_primary = self.get_primary_params(options);
        if configured_primary.is_empty() {
            for primary in &self.metadata.primary_columns {
                condition = condition.add(ColumnTrait::eq(
                    &primary.column.clone(),
                    model.get(primary.column),
                ));
                has_primary = true;
            }
        } else {
            for field in configured_primary {
                let column = self.column_for_field(&field)?;
                condition = condition.add(ColumnTrait::eq(&column.clone(), model.get(column)));
                has_primary = true;
            }
        }

        if !has_primary {
            return Ok(model);
        }

        E::find()
            .filter(condition)
            .one(&self.db)
            .await?
            .ok_or_else(|| SeaOrmCrudError::NotFound(self.alias().to_owned()))
    }

    fn check_sql_injection(&self, field: &str) -> SeaOrmCrudResult<()> {
        if self
            .sql_injection_regex
            .iter()
            .any(|regex| regex.is_match(field))
        {
            Err(SeaOrmCrudError::BadRequest(format!(
                "SQL injection detected: \"{}\"",
                field
            )))
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SConditionKey {
    And,
    Or,
}

fn normalize_operator(operator: &str) -> String {
    if operator.starts_with('$') {
        operator.to_owned()
    } else {
        format!("${operator}")
    }
}

fn finite_number(value: Option<f64>) -> bool {
    value.is_some_and(f64::is_finite)
}

fn page_info<T>(
    data: Vec<T>,
    total: usize,
    limit: usize,
    offset: usize,
) -> GetManyDefaultResponse<T> {
    GetManyDefaultResponse {
        count: data.len(),
        data,
        total,
        page: if limit == 0 { 1 } else { offset / limit + 1 },
        page_count: if limit == 0 || total == 0 {
            1
        } else {
            total.div_ceil(limit)
        },
    }
}

fn f64_to_u64(value: f64) -> Option<u64> {
    if value.is_finite() && value >= 0.0 {
        Some(value as u64)
    } else {
        None
    }
}

fn invalid_filter_value(field: &str) -> SeaOrmCrudError {
    SeaOrmCrudError::BadRequest(format!("Invalid column '{}' value", field))
}

fn json_array_values<'a>(
    value: Option<&'a JsonValue>,
    field: &str,
    required_len: Option<usize>,
) -> SeaOrmCrudResult<&'a [JsonValue]> {
    let Some(JsonValue::Array(values)) = value else {
        return Err(SeaOrmCrudError::BadRequest(format!(
            "Invalid column '{}' value",
            field
        )));
    };
    if values.is_empty() || required_len.is_some_and(|len| values.len() != len) {
        return Err(SeaOrmCrudError::BadRequest(format!(
            "Invalid column '{}' value",
            field
        )));
    }
    Ok(values)
}

fn json_scalar_text(value: Option<&JsonValue>, field: &str) -> SeaOrmCrudResult<String> {
    match value {
        Some(JsonValue::String(value)) => Ok(value.clone()),
        Some(JsonValue::Number(value)) => Ok(value.to_string()),
        Some(JsonValue::Bool(value)) => Ok(value.to_string()),
        _ => Err(SeaOrmCrudError::BadRequest(format!(
            "Invalid column '{}' value",
            field
        ))),
    }
}

fn lower_sea_value(value: Value) -> Value {
    match value {
        Value::String(Some(value)) => Value::String(Some(Box::new(value.to_lowercase()))),
        other => other,
    }
}

/// Repository selection for domain adapters. Reads use the optional replica.
/// A transaction binds both paths to the same connection until commit or rollback.
pub struct BaseCrudService<E: EntityTrait, C = DatabaseConnection> {
    write: SeaOrmCrudService<E, C>,
    read: Option<SeaOrmCrudService<E, C>>,
}

impl<E, C> BaseCrudService<E, C>
where
    C: ConnectionTrait + TransactionTrait,
    E: EntityTrait,
    E::Model: Clone + IntoActiveModel<E::ActiveModel> + ModelTrait<Entity = E> + Send + Sync,
    E::ActiveModel: ActiveModelTrait<Entity = E> + Clone + Send + TryIntoModel<E::Model>,
    E::Column: ColumnTrait + Clone + Send + Sync + 'static,
    E::PrimaryKey: PrimaryKeyToColumn<Column = E::Column> + Iterable,
{
    pub fn new(db: C, metadata: SeaOrmCrudMetadata<E>) -> Self {
        Self { write: SeaOrmCrudService::new(db, metadata), read: None }
    }

    /// Configure a per-operation timestamp on the write and optional read repositories.
    pub fn with_soft_delete_timestamp(mut self, column: E::Column) -> Self {
        self.write = self.write.with_soft_delete_timestamp(column);
        self.read = self.read.map(|repo| repo.with_soft_delete_timestamp(column));
        self
    }

    pub fn get_repo(&self) -> &SeaOrmCrudService<E, C> {
        &self.write
    }

    pub fn get_read_repo(&self) -> &SeaOrmCrudService<E, C> {
        self.read.as_ref().unwrap_or(&self.write)
    }

    pub async fn get_many(&self, req: &CrudRequest) -> SeaOrmCrudResult<GetManyResult<E::Model>> {
        self.get_read_repo().get_many(req).await
    }

    pub async fn get_one(&self, req: &CrudRequest) -> SeaOrmCrudResult<E::Model> {
        self.get_read_repo().get_one(req).await
    }

    pub async fn base_create_one(&self, dto: E::ActiveModel) -> SeaOrmCrudResult<E::Model> {
        self.write.base_create_one(dto).await
    }

    pub async fn base_create_many(&self, bulk: Vec<E::ActiveModel>) -> SeaOrmCrudResult<Vec<E::Model>> {
        self.write.base_create_many(bulk).await
    }


    /// Read with a typed domain condition. All tenant and visibility predicates
    /// belong in the condition, including any soft-delete scope.
    pub async fn find_one_by(&self, condition: Condition) -> SeaOrmCrudResult<Option<E::Model>> {
        Ok(E::find().filter(condition).one(self.get_read_repo().db()).await?)
    }

    /// Count the same scoped set before applying the requested window.
    pub async fn find_and_count_by(
        &self,
        condition: Condition,
        order: impl IntoIterator<Item = (E::Column, sea_orm::Order)>,
        limit: Option<i64>,
        offset: i64,
    ) -> SeaOrmCrudResult<(Vec<E::Model>, u64)> {
        let window = |n| u64::try_from(n).map_err(|_| SeaOrmCrudError::BadRequest("Invalid pagination".into()));
        let offset = window(offset)?;
        let limit = limit.map(window).transpose()?;
        let db = self.get_read_repo().db();
        let mut query = E::find().filter(condition);
        let total = query.clone().count(db).await?;
        for (column, direction) in order {
            query = query.order_by(column, direction);
        }
        if let Some(limit) = limit {
            query = query.limit(limit);
        }
        if offset > 0 {
            query = query.offset(offset);
        }
        Ok((query.all(db).await?, total))
    }

    /// Execute a scoped write in one statement on a RETURNING-capable backend.
    /// Never follow a write with a lookup on a possibly stale read replica.
    pub async fn update_by_returning(
        &self,
        condition: Condition,
        dto: E::ActiveModel,
    ) -> SeaOrmCrudResult<Vec<E::Model>> {
        let db = self.get_repo().db();
        if !db.support_returning() {
            return Err(SeaOrmCrudError::BadRequest("UPDATE RETURNING is not supported".into()));
        }
        Ok(E::update_many().set(dto).filter(condition).exec_with_returning(db).await?)
    }

    pub async fn update_by(&self, condition: Condition, dto: E::ActiveModel) -> SeaOrmCrudResult<bool> {
        self.write.update_by_condition(condition, dto).await
    }

    pub async fn delete_by(&self, condition: Condition) -> SeaOrmCrudResult<bool> {
        self.write.delete_by_condition(condition).await
    }

    pub async fn soft_delete(&self, condition: Condition) -> SeaOrmCrudResult<bool> {
        self.write.soft_delete(condition).await
    }

    pub async fn soft_remove(&self, models: &[E::Model]) -> SeaOrmCrudResult<bool> {
        self.write.soft_remove(models).await
    }
}

impl<E> BaseCrudService<E>
where
    E: EntityTrait,
    E::Model: Clone + IntoActiveModel<E::ActiveModel> + ModelTrait<Entity = E> + Send + Sync,
    E::ActiveModel: ActiveModelTrait<Entity = E> + Clone + Send + TryIntoModel<E::Model>,
    E::Column: ColumnTrait + Clone + Send + Sync + 'static,
    E::PrimaryKey: PrimaryKeyToColumn<Column = E::Column> + Iterable,
{
    /// Initialize the base service from the same connection supplied by
    /// SeaModule::forFeature and InjectRepository, including named connections.
    #[cfg(feature = "native-http")]
    pub fn from_repository(rows: &nest_sea::Repository<E>) -> Self {
        let db = rows.connection();
        let metadata = SeaOrmCrudMetadata::from_entity(E::default().table_name(), db.get_database_backend());
        Self::new(db.clone(), metadata)
    }

    /// Preserve this service's read policy and expose Nest HTTP errors.
    #[cfg(feature = "native-http")]
    pub fn into_http(self) -> crud::HttpCrudService<Self>
    where
        Self: crud::NativeCrudService,
    {
        crud::HttpCrudService(self)
    }

    pub fn with_read_connection(mut self, read: DatabaseConnection) -> Self {
        let mut repo = SeaOrmCrudService::new(read, self.write.metadata.clone());
        repo.timestamp_deletes = self.write.timestamp_deletes;
        self.read = Some(repo);
        self
    }

    pub fn with_transaction(&self, tx: DatabaseTransaction) -> BaseCrudService<E, DatabaseTransaction> {
        let mut service = BaseCrudService::new(tx, self.write.metadata.clone());
        service.write.timestamp_deletes = self.write.timestamp_deletes;
        service
    }
}

impl<E: EntityTrait> BaseCrudService<E, DatabaseTransaction> {
    pub fn into_transaction(self) -> DatabaseTransaction {
        self.write.db
    }
}
