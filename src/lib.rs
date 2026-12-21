//! Rust port of `libs/packages/crud-typeorm/src`.
//!
//! `SeaOrmCrudService` executes CRUD requests through SeaORM entities,
//! `DatabaseConnection`, `Select<E>`, and `RelationDef`.

mod column_value;
pub mod index;
mod request;
#[cfg(feature = "native-http")]
mod native_service;
pub mod seaorm_crud_service;

pub use index::*;

pub use seaorm_crud_service::BaseCrudService;

mod postgres_search;
pub use postgres_search::{PostgresFilterOptions, push_postgres_filter, push_postgres_filter_with};
