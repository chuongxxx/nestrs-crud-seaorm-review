use std::sync::Arc;

use crud::{
    CrudActions, CrudOptions, CrudRequestInterceptor, MergedCrudOptions, ModelOptions, ParamOption,
    QueryMap,
};
use crud_seaorm::{
    CreateManyDto, CrudRequest, GetManyResult, JoinOption, SeaOrmCrudError, SeaOrmCrudMetadata,
    SeaOrmCrudRelation, SeaOrmCrudService,
};
use sea_orm::{
    ActiveValue::Set, ConnectOptions, ConnectionTrait, Database, DatabaseBackend, EntityTrait,
    Schema, Value, entity::prelude::*,
};
use serde_json::{Value as JsonValue, json};

mod record {
    use super::*;
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
    #[sea_orm(table_name = "crud_records")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i32,
        pub tenant: i32,
        #[sea_orm(unique)]
        pub label: String,
        pub qty: i32,
        pub external_id: Option<i64>,
        pub observed_at: Option<chrono::NaiveDateTime>,
        pub deleted_at: Option<i32>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(has_many = "super::child::Entity")]
        Children,
    }

    impl Related<super::child::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::Children.def()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

mod child {
    use super::*;
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "crud_children")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i32,
        pub record_id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(
            belongs_to = "super::record::Entity",
            from = "Column::RecordId",
            to = "super::record::Column::Id"
        )]
        Record,
    }

    impl Related<super::record::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::Record.def()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

fn model(id: i32, tenant: i32, label: &str, qty: i32) -> record::ActiveModel {
    record::ActiveModel {
        id: Set(id),
        tenant: Set(tenant),
        label: Set(label.to_owned()),
        qty: Set(qty),
        ..Default::default()
    }
}

fn request(
    options: &MergedCrudOptions,
    action: CrudActions,
    id: Option<i32>,
    query: &[(&str, &[&str])],
    tenant: i32,
) -> CrudRequest {
    let query = query
        .iter()
        .map(|(key, values)| {
            (
                (*key).to_owned(),
                values.iter().copied().map(str::to_owned).collect(),
            )
        })
        .collect::<QueryMap>();
    let params = id.map(|id| [("id".to_owned(), id.to_string())].into_iter().collect());
    CrudRequestInterceptor::prepare(
        &query,
        params.as_ref(),
        options,
        action,
        Some(&json!({ "tenant": tenant })),
    )
    .unwrap()
    .into()
}

fn options() -> MergedCrudOptions {
    let mut options: MergedCrudOptions = CrudOptions::new(ModelOptions::new("record")).into();
    options
        .params
        .insert("id".to_owned(), ParamOption::primary_number("id"));
    options.query.soft_delete = true;
    options.query.max_limit = Some(2);
    options.routes.delete_one_base.return_deleted = true;
    options.auth.filter = Some(Arc::new(|user| Some(json!({ "tenant": user["tenant"] }))));
    options.auth.persist = Some(Arc::new(|user| json!({ "tenant": user["tenant"] })));
    options
}

async fn exercise(url: &str) {
    let mut connection = ConnectOptions::new(url);
    if url.starts_with("sqlite:") {
        connection.max_connections(1);
    }
    let db = Database::connect(connection).await.unwrap();
    let backend = db.get_database_backend();
    let schema = Schema::new(backend);
    db.execute(backend.build(&schema.create_table_from_entity(record::Entity)))
        .await
        .unwrap();
    db.execute(backend.build(&schema.create_table_from_entity(child::Entity)))
        .await
        .unwrap();
    let metadata = SeaOrmCrudMetadata::<record::Entity>::from_entity("record", backend)
        .with_soft_delete(record::Column::DeletedAt, Value::Int(Some(1)))
        .with_relation(
            "children",
            SeaOrmCrudRelation::new(
                "children",
                || record::Relation::Children.def(),
                vec!["id".to_owned(), "record_id".to_owned()],
                vec!["id".to_owned()],
            ),
        );
    let service = Arc::new(SeaOrmCrudService::new(db, metadata));
    let options = options();
    let create = request(&options, CrudActions::CreateOne, None, &[], 10);
    let one = request(&options, CrudActions::ReadOne, Some(1), &[], 10);
    let scoped_out = request(&options, CrudActions::ReadOne, Some(1), &[], 20);
    let alpha = service
        .create_one(&create, model(1, 999, "Alpha", 4))
        .await
        .unwrap();
    assert_eq!(alpha.tenant, 10);
    assert!(matches!(
        service.get_one(&scoped_out).await,
        Err(SeaOrmCrudError::NotFound(_))
    ));
    assert!(matches!(
        service.delete_one(&scoped_out).await,
        Err(SeaOrmCrudError::NotFound(_))
    ));
    let bulk = CreateManyDto {
        bulk: vec![model(2, 0, "beta", 9), model(3, 0, "Gamma", 2)],
    };
    assert_eq!(service.create_many(&create, bulk).await.unwrap().len(), 2);
    let invalid = CreateManyDto {
        bulk: vec![model(4, 0, "rolled back", 8), model(5, 0, "beta", 1)],
    };
    assert!(matches!(
        service.create_many(&create, invalid).await,
        Err(SeaOrmCrudError::Db(_))
    ));
    assert!(
        record::Entity::find_by_id(4)
            .one(service.db())
            .await
            .unwrap()
            .is_none()
    );
    let find = request(
        &options,
        CrudActions::ReadAll,
        None,
        &[
            ("filter", &["label||$eqL||ALPHA"]),
            ("or", &["qty||$in||9"]),
            ("sort", &["qty,DESC"]),
            ("fields", &["label"]),
            ("page", &["1"]),
            ("limit", &["100"]),
        ],
        10,
    );
    let GetManyResult::Page(page) = service.get_many_json(&find).await.unwrap() else {
        panic!("pagination expected");
    };
    assert_eq!(page.total, 2);
    assert_eq!(
        page.data,
        vec![
            json!({"id":2,"label":"beta"}),
            json!({"id":1,"label":"Alpha"})
        ]
    );
    let invalid_search = request(
        &options,
        CrudActions::ReadAll,
        None,
        &[("s", &[r#"{"qty":{"$madeUp":1}}"#])],
        10,
    );
    assert!(matches!(
        service.get_many(&invalid_search).await,
        Err(SeaOrmCrudError::BadRequest(_))
    ));
    let invalid_type = json!({ "qty": "large" });
    assert!(matches!(
        service.create_active_model(invalid_type.as_object().unwrap()),
        Err(SeaOrmCrudError::BadRequest(_))
    ));

    let updated = service
        .update_one(
            &one,
            record::ActiveModel {
                qty: Set(14),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.qty, 14);
    let mut options_override = options.clone();
    options_override
        .routes
        .update_one_base
        .allow_params_override = true;
    let req = request(&options_override, CrudActions::UpdateOne, Some(1), &[], 10);
    assert!(matches!(
        service
            .update_one(
                &req,
                record::ActiveModel {
                    id: Set(2),
                    ..Default::default()
                }
            )
            .await,
        Err(SeaOrmCrudError::BadRequest(_))
    ));
    let replace = request(&options, CrudActions::ReplaceOne, Some(6), &[], 10);
    let inserted = service
        .replace_one(&replace, model(99, 0, "upserted", 6))
        .await
        .unwrap();
    assert_eq!(inserted.id, 6);
    assert_eq!(service.delete_one(&one).await.unwrap().unwrap().id, 1);
    assert!(matches!(
        service.get_one(&one).await,
        Err(SeaOrmCrudError::NotFound(_))
    ));
    let included = request(
        &options,
        CrudActions::ReadOne,
        Some(1),
        &[("includeDeleted", &["1"])],
        10,
    );
    assert_eq!(
        service.get_one(&included).await.unwrap().deleted_at,
        Some(1)
    );
    // The template entities use a TypeORM @DeleteDateColumn even on routes
    // with no query.softDelete option: the flag controls deletion behavior and
    // public opt-in, not whether the default read includes tombstones.
    let mut hard_delete_options = options.clone();
    hard_delete_options.query.soft_delete = false;
    let hidden_when_disabled = request(
        &hard_delete_options,
        CrudActions::ReadOne,
        Some(1),
        &[("includeDeleted", &["1"])],
        10,
    );
    assert!(matches!(
        service.get_one(&hidden_when_disabled).await,
        Err(SeaOrmCrudError::NotFound(_))
    ));
    let list_active = request(&hard_delete_options, CrudActions::ReadAll, None, &[], 10);
    let GetManyResult::Data(active) = service.get_many_json(&list_active).await.unwrap() else {
        panic!("unpaginated data expected");
    };
    assert!(active.iter().all(|record| record["id"] != 1));
    let hard_delete = request(
        &hard_delete_options,
        CrudActions::DeleteOne,
        Some(1),
        &[],
        10,
    );
    assert!(matches!(
        service.delete_one(&hard_delete).await,
        Err(SeaOrmCrudError::NotFound(_))
    ));

    assert_eq!(service.recover_one(&one).await.unwrap().deleted_at, None);
    let unmapped = request(&options, CrudActions::DeleteOne, None, &[], 10);
    assert!(matches!(
        service.delete_one(&unmapped).await,
        Err(SeaOrmCrudError::BadRequest(_))
    ));

    child::Entity::insert_many([
        child::ActiveModel {
            id: Set(1),
            record_id: Set(1),
        },
        child::ActiveModel {
            id: Set(2),
            record_id: Set(1),
        },
    ])
    .exec(service.db())
    .await
    .unwrap();
    let mut joined_options = options.clone();
    joined_options.query.join.insert(
        "children".to_owned(),
        crud::JoinOption {
            required: true,
            ..Default::default()
        },
    );
    let joined = request(
        &joined_options,
        CrudActions::ReadAll,
        None,
        &[("join", &["children"]), ("page", &["1"])],
        10,
    );
    assert_eq!(
        joined.options.query.join["children"],
        JoinOption {
            required: true,
            ..Default::default()
        }
    );
    let GetManyResult::Page(page) = service.get_many(&joined).await.unwrap() else {
        panic!("pagination expected");
    };
    assert_eq!(page.total, 1);
    assert_eq!(page.data.len(), 1);

    let join_payload = request(
        &joined_options,
        CrudActions::ReadAll,
        None,
        &[
            ("join", &["children||record_id"]),
            ("fields", &["label"]),
            ("page", &["1"]),
        ],
        10,
    );
    let GetManyResult::Page(page) = service.get_many_json(&join_payload).await.unwrap() else {
        panic!("pagination expected");
    };
    assert_eq!(page.total, 1);
    assert_eq!(
        page.data,
        vec![
            json!({ "id":1, "label":"Alpha", "children":[{"id":1,"record_id":1},{"id":2,"record_id":1}] })
        ]
    );

    let without_children = request(
        &joined_options,
        CrudActions::DeleteOne,
        Some(2),
        &[("join", &["children"])],
        10,
    );
    assert!(matches!(
        service.delete_one(&without_children).await,
        Err(SeaOrmCrudError::NotFound(_))
    ));

    if backend != DatabaseBackend::Sqlite {
        let mut tasks = tokio::task::JoinSet::new();
        for id in 10..18 {
            let service = Arc::clone(&service);
            let create = create.clone();
            tasks.spawn(async move {
                service
                    .create_one(&create, model(id, 0, &format!("parallel-{id}"), id))
                    .await
                    .unwrap()
                    .id
            });
        }
        let mut ids = Vec::new();
        while let Some(id) = tasks.join_next().await {
            ids.push(id.unwrap());
        }
        ids.sort_unstable();
        assert_eq!(ids, (10..18).collect::<Vec<_>>());
    }
    // Bind the large integer from its exact JSON string rather than converting
    // it through a floating point number, and normalize the RFC3339 offset
    // before binding to the timezone-free SQL column.
    let dto = json!({
        "id": 21,
        "label": "boundary",
        "qty": 1,
        "external_id": "9223372036854775807",
        "observed_at": "2026-12-16T18:35:12+07:00"
    });
    let inserted = service
        .create_one(
            &create,
            service
                .create_active_model(dto.as_object().unwrap())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(inserted.external_id, Some(i64::MAX));
    let boundary = request(
        &options,
        CrudActions::ReadAll,
        None,
        &[(
            "s",
            &[
                r#"{"external_id":{"$eq":"9223372036854775807"},"observed_at":{"$eq":"2026-12-16T11:35:12Z"}}"#,
            ],
        )],
        10,
    );
    let GetManyResult::Data(found) = service.get_many(&boundary).await.unwrap() else {
        panic!("unpaginated data expected");
    };
    assert_eq!(found, vec![inserted]);

    let value: JsonValue = service.get_one_json(&one).await.unwrap();
    assert_eq!(value["qty"], 14);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_crud() {
    exercise("sqlite::memory:").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an empty PostgreSQL test database via CRUD_TEST_POSTGRES"]
async fn postgres_crud() {
    exercise(&std::env::var("CRUD_TEST_POSTGRES").unwrap()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an empty MySQL test database via CRUD_TEST_MYSQL"]
async fn mysql_crud() {
    exercise(&std::env::var("CRUD_TEST_MYSQL").unwrap()).await;
}

#[cfg(feature = "native-http")]
#[tokio::test]
async fn native_crud_service_dispatch_preserves_tenant_and_projection() {
    use crud::NativeCrudService;
    let mut connection = ConnectOptions::new("sqlite::memory:");
    connection.max_connections(1);
    let db = Database::connect(connection).await.unwrap();
    let backend = db.get_database_backend();
    db.execute(backend.build(&Schema::new(backend).create_table_from_entity(record::Entity)))
        .await.unwrap();
    let service = crud_seaorm::BaseCrudService::new(db,
        SeaOrmCrudMetadata::<record::Entity>::from_entity("record", backend)
            .with_soft_delete(record::Column::DeletedAt, Value::Int(Some(1))));
    let mut options = options();
    options.query.exclude = Some(vec!["external_id".into()]);
    let prepare = |action, id: Option<&str>, tenant| {
        let params = id.map(|id| [("id".to_owned(), id.to_owned())].into_iter().collect());
        CrudRequestInterceptor::prepare(&QueryMap::new(), params.as_ref(), &options,
            action, Some(&json!({"tenant":tenant}))).unwrap()
    };
    let created = NativeCrudService::create_one(&service,
        prepare(CrudActions::CreateOne, None, 10),
        json!({"id":1,"tenant":999,"label":"native","qty":1,"external_id":42}))
        .await.unwrap();
    assert_eq!(created["tenant"], 10);
    assert!(created.get("external_id").is_none());
    let denied = NativeCrudService::get_one(&service,
        prepare(CrudActions::ReadOne, Some("1"), 20)).await.unwrap_err();
    assert_eq!(denied.status, 404);
    let updated = NativeCrudService::update_one(&service,
        prepare(CrudActions::UpdateOne, Some("1"), 10), json!({"qty":2}))
        .await.unwrap();
    assert_eq!(updated["qty"], 2);
    assert_eq!(updated["label"], "native");
    let listed = NativeCrudService::get_many(&service,
        prepare(CrudActions::ReadAll, None, 10)).await.unwrap();
    assert_eq!(listed[0]["id"], 1);
    assert!(listed[0].get("external_id").is_none());
    let deleted = NativeCrudService::delete_one(&service,
        prepare(CrudActions::DeleteOne, Some("1"), 10)).await.unwrap();
    assert_eq!(deleted["id"], 1);
    let recovered = NativeCrudService::recover_one(&service,
        prepare(CrudActions::RecoverOne, Some("1"), 10)).await.unwrap();
    assert_eq!(recovered, JsonValue::Null);
    assert_eq!(NativeCrudService::get_one(&service,
        prepare(CrudActions::ReadOne, Some("1"), 10)).await.unwrap()["id"], 1);

    let http = service.into_http();
    let row = NativeCrudService::get_one(&http,
        prepare(CrudActions::ReadOne, Some("1"), 10)).await.unwrap();
    assert_eq!(row["id"], 1);
    assert!(row.get("external_id").is_none());
    assert!(NativeCrudService::get_one(&http,
        prepare(CrudActions::ReadOne, Some("1"), 20)).await.is_err());
}

#[tokio::test]
async fn base_service_routes_reads_and_rolls_back_both_paths() {
    use sea_orm::{Condition, TransactionTrait};
    async fn database() -> sea_orm::DatabaseConnection {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1);
        let db = Database::connect(options).await.unwrap();
        let backend = db.get_database_backend();
        db.execute(backend.build(&Schema::new(backend).create_table_from_entity(record::Entity)))
            .await.unwrap();
        db
    }
    let base = crud_seaorm::BaseCrudService::new(database().await,
        SeaOrmCrudMetadata::<record::Entity>::from_entity("record", DatabaseBackend::Sqlite)
            .with_soft_delete(record::Column::DeletedAt, Value::Int(Some(1))));
    let row = base.base_create_one(model(1, 10, "one", 1)).await.unwrap();
    assert_eq!(base.get_read_repo().find_all().await.unwrap().len(), 1);
    let base = base.with_read_connection(database().await);
    assert!(base.get_read_repo().find_all().await.unwrap().is_empty());
    let tenant = || Condition::all().add(record::Column::Tenant.eq(10));
    assert_eq!(base.find_one_by(tenant()).await.unwrap(), None);
    let tx = base.with_transaction(base.get_repo().db().begin().await.unwrap());
    assert_eq!(tx.find_one_by(tenant()).await.unwrap(), Some(row.clone()));
    tx.base_create_one(model(2, 10, "two", 2)).await.unwrap();
    tx.base_create_one(model(3, 11, "other", 3)).await.unwrap();
    let order = [(record::Column::Id, sea_orm::Order::Asc)];
    let (page, total) = tx.find_and_count_by(tenant(), order, Some(1), 1).await.unwrap();
    assert_eq!(total, 2);
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].id, 2);
    assert!(tx.find_and_count_by(tenant(), [], Some(-1), 0).await.is_err());
    let patch = record::ActiveModel { qty: Set(4), ..Default::default() };
    let updated = tx.update_by_returning(tenant(), patch).await;
    if tx.get_repo().db().support_returning() {
        let rows = updated.unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.qty == 4 && row.tenant == 10));
    } else {
        assert!(matches!(updated, Err(SeaOrmCrudError::BadRequest(_))));
        assert_eq!(tx.find_one_by(Condition::all().add(record::Column::Id.eq(1))).await.unwrap().unwrap().qty, 1);
    }
    tx.into_transaction().rollback().await.unwrap();
    let tx = base.with_transaction(base.get_repo().db().begin().await.unwrap());
    assert!(tx.soft_remove(&[row]).await.unwrap());
    assert_eq!(tx.get_read_repo().find_all().await.unwrap()[0].deleted_at, Some(1));
    assert!(!tx.soft_delete(Condition::all().add(record::Column::Id.eq(1))).await.unwrap());
    tx.into_transaction().rollback().await.unwrap();
    assert_eq!(base.get_repo().find_all().await.unwrap()[0].deleted_at, None);
}

mod timestamp_record {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "timestamp_records")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i32,
        pub tenant: i32,
        pub deleted_at: Option<DateTimeWithTimeZone>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

#[tokio::test]
async fn timestamp_soft_delete_is_per_operation_and_transactional() {
    use sea_orm::{Condition, TransactionTrait};
    use timestamp_record::{ActiveModel, Column, Entity};
    let mut options_db = ConnectOptions::new("sqlite::memory:");
    options_db.max_connections(1);
    let db = Database::connect(options_db).await.unwrap();
    let backend = db.get_database_backend();
    db.execute(backend.build(&Schema::new(backend).create_table_from_entity(Entity)))
        .await
        .unwrap();
    let service = crud_seaorm::BaseCrudService::<Entity>::new(
        db.clone(),
        SeaOrmCrudMetadata::from_entity("record", backend),
    )
    .with_soft_delete_timestamp(Column::DeletedAt)
    .with_read_connection(db.clone());
    let mut rows = Vec::new();
    for id in 1..=3 {
        rows.push(service.base_create_one(ActiveModel {
            id: Set(id),
            tenant: Set(10),
            ..Default::default()
        }).await.unwrap());
    }
    let tx = service.with_transaction(db.begin().await.unwrap());
    assert!(tx.soft_remove(&rows[..2]).await.unwrap());
    let first = tx.get_repo().find_one_by_condition(Condition::all().add(Column::Id.eq(1)))
        .await.unwrap().unwrap().deleted_at.unwrap();
    let second = tx.get_repo().find_one_by_condition(Condition::all().add(Column::Id.eq(2)))
        .await.unwrap().unwrap().deleted_at.unwrap();
    assert_eq!(first, second);
    assert!(!tx.soft_delete(Condition::all().add(Column::Id.eq(1))).await.unwrap());
    tx.into_transaction().rollback().await.unwrap();
    assert!(service.get_read_repo().find_all().await.unwrap().iter().all(|row| row.deleted_at.is_none()));

    std::thread::sleep(std::time::Duration::from_millis(25));
    let opts = options();
    let req = |action| request(&opts, action, Some(3), &[], 10);
    service.get_repo().delete_one(&req(CrudActions::DeleteOne)).await.unwrap();
    let deleted = Entity::find_by_id(3).one(&db).await.unwrap().unwrap();
    assert!(deleted.deleted_at.unwrap() > first);
    assert!(matches!(service.get_one(&req(CrudActions::ReadOne)).await,
        Err(SeaOrmCrudError::NotFound(_))));
    let restored = service.get_repo().recover_one(&req(CrudActions::RecoverOne)).await.unwrap();
    assert!(restored.deleted_at.is_none());
    assert_eq!(service.get_one(&req(CrudActions::ReadOne)).await.unwrap().id, 3);
}
