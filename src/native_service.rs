//! Direct implementation of the published native CRUD service contract.
//! No application-level route dispatcher, parser or persistence wrapper.
use crud::{
    CrudHttpException, NativeCrudService, PreparedCrudRequest,
    create_crud_bad_request_exception, create_crud_not_found_exception,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, Iterable,
    ModelTrait, PrimaryKeyToColumn, TryIntoModel,
};
use serde::Serialize;
use serde_json::Value;

use crate::{CreateManyDto, CrudRequest, SeaOrmCrudError, SeaOrmCrudService};

fn internal_error() -> CrudHttpException {
    CrudHttpException {
        status: 500,
        code: "internal-server-error",
        key: "errors.common.internal",
        message: "Internal server error",
    }
}

fn http_error(error: SeaOrmCrudError) -> CrudHttpException {
    match error {
        SeaOrmCrudError::BadRequest(_) => create_crud_bad_request_exception(),
        SeaOrmCrudError::NotFound(_) => create_crud_not_found_exception(),
        // Database internals must not be disclosed to clients.
        SeaOrmCrudError::Db(_) => internal_error(),
    }
}

fn to_json(value: impl Serialize) -> Result<Value, CrudHttpException> {
    serde_json::to_value(value).map_err(|_| internal_error())
}

impl<E> SeaOrmCrudService<E>
where
    E: EntityTrait + Send + Sync + 'static,
    E::Model: Clone + IntoActiveModel<E::ActiveModel> + ModelTrait<Entity = E>
        + Serialize + Send + Sync,
    E::ActiveModel: ActiveModelTrait<Entity = E> + Clone + Send + TryIntoModel<E::Model>,
    E::Column: ColumnTrait + Clone + Send + Sync + 'static,
    E::PrimaryKey: PrimaryKeyToColumn<Column = E::Column> + Iterable,
{
    fn native_model(&self, body: Value) -> Result<E::ActiveModel, CrudHttpException> {
        self.create_active_model(body.as_object().ok_or_else(create_crud_bad_request_exception)?)
            .map_err(http_error)
    }

    /// Apply the same root-column allow/exclude/persist projection used for
    /// reads to mutation results. A model may serialize a property name or
    /// its mapped database name; never expose arbitrary serialized keys.
    fn native_result(&self, model: E::Model, request: &CrudRequest) -> Result<Value, CrudHttpException> {
        let row = to_json(model)?;
        let row = row.as_object().ok_or_else(internal_error)?;
        let mut projected = serde_json::Map::new();
        for name in self.get_select(&request.parsed, &request.options.query) {
            let field = name.strip_prefix(self.alias())
                .and_then(|rest| rest.strip_prefix('.'))
                .ok_or_else(internal_error)?;
            let database_name = self.metadata().database_name_for_field(field)
                .ok_or_else(internal_error)?;
            if let Some(value) = row.get(field).or_else(|| row.get(database_name)) {
                projected.insert(field.to_owned(), value.clone());
            }
        }
        Ok(Value::Object(projected))
    }
}

impl<E> NativeCrudService for SeaOrmCrudService<E>
where
    E: EntityTrait + Send + Sync + 'static,
    E::Model: Clone + IntoActiveModel<E::ActiveModel> + ModelTrait<Entity = E>
        + Serialize + Send + Sync,
    E::ActiveModel: ActiveModelTrait<Entity = E> + Clone + Send + TryIntoModel<E::Model>,
    E::Column: ColumnTrait + Clone + Send + Sync + 'static,
    E::PrimaryKey: PrimaryKeyToColumn<Column = E::Column> + Iterable,
{
    async fn get_many(&self, request: PreparedCrudRequest) -> Result<Value, CrudHttpException> {
        to_json(self.get_many_json(&request.into()).await.map_err(http_error)?)
    }

    async fn get_one(&self, request: PreparedCrudRequest) -> Result<Value, CrudHttpException> {
        self.get_one_json(&request.into()).await.map_err(http_error)
    }

    async fn create_one(&self, request: PreparedCrudRequest, body: Value) -> Result<Value, CrudHttpException> {
        let request = request.into();
        let model = SeaOrmCrudService::create_one(self, &request, self.native_model(body)?)
            .await.map_err(http_error)?;
        self.native_result(model, &request)
    }

    async fn create_many(&self, request: PreparedCrudRequest, body: crud::CreateManyDto<Value>) -> Result<Value, CrudHttpException> {
        let request = request.into();
        let bulk = body.bulk.into_iter().map(|body| self.native_model(body))
            .collect::<Result<Vec<_>, _>>()?;
        let models = SeaOrmCrudService::create_many(self, &request, CreateManyDto { bulk })
            .await.map_err(http_error)?;
        Ok(Value::Array(models.into_iter().map(|model| self.native_result(model, &request))
            .collect::<Result<Vec<_>, _>>()?))
    }

    async fn update_one(&self, request: PreparedCrudRequest, body: Value) -> Result<Value, CrudHttpException> {
        let request = request.into();
        let model = SeaOrmCrudService::update_one(self, &request, self.native_model(body)?)
            .await.map_err(http_error)?;
        self.native_result(model, &request)
    }

    async fn replace_one(&self, request: PreparedCrudRequest, body: Value) -> Result<Value, CrudHttpException> {
        let request = request.into();
        let model = SeaOrmCrudService::replace_one(self, &request, self.native_model(body)?)
            .await.map_err(http_error)?;
        self.native_result(model, &request)
    }

    async fn delete_one(&self, request: PreparedCrudRequest) -> Result<Value, CrudHttpException> {
        let request = request.into();
        match SeaOrmCrudService::delete_one(self, &request).await.map_err(http_error)? {
            Some(model) => self.native_result(model, &request),
            None => Ok(Value::Null),
        }
    }

    async fn recover_one(&self, request: PreparedCrudRequest) -> Result<Value, CrudHttpException> {
        let request: CrudRequest = request.into();
        let model = SeaOrmCrudService::recover_one(self, &request).await.map_err(http_error)?;
        if request.options.routes.recover_one_base.return_recovered {
            self.native_result(model, &request)
        } else {
            Ok(Value::Null)
        }
    }
}

impl<E> crud::BaseCrudService for crate::BaseCrudService<E>
where
    E: EntityTrait + Send + Sync + 'static,
    E::Model: Serialize + Clone + IntoActiveModel<E::ActiveModel> + ModelTrait<Entity = E> + Send + Sync,
    E::ActiveModel: ActiveModelTrait<Entity = E> + Clone + Send + TryIntoModel<E::Model>,
    E::Column: ColumnTrait + Clone + Send + Sync + 'static,
    E::PrimaryKey: PrimaryKeyToColumn<Column = E::Column> + Iterable,
{
    async fn repository(
        &self,
        action: crud::CrudActions,
        _: &mut PreparedCrudRequest,
    ) -> Result<&dyn crud::CrudRepository, CrudHttpException> {
        Ok(match action {
            crud::CrudActions::ReadAll | crud::CrudActions::ReadOne => self.get_read_repo(),
            _ => self.get_repo(),
        })
    }
}
