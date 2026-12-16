//! Rust port of `libs/packages/crud-typeorm/src`.
//!
//! `SeaOrmCrudService` executes CRUD requests through SeaORM entities,
//! `DatabaseConnection`, `Select<E>`, and `RelationDef`.

mod column_value;
pub mod index;
mod request;
pub mod seaorm_crud_service;

pub use index::*;
