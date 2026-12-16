# nestrs-crud-seaorm

SeaORM backend for the e-polaris CRUD request and service contract. Construct
`SeaOrmCrudService<E>` with a `DatabaseConnection` and metadata for the entity.
Convert the result of `crud::CrudRequestInterceptor::prepare` to the backend's
`CrudRequest` with `.into()`.

`get_one` and `get_many` return complete entity models. The JSON variants apply
the requested field selection and the configured allow, exclude, and persist
lists. Direct SeaORM relations participate in SQL selection and pagination.
The JSON methods load selected direct relation fields in batches, including
the related primary keys. Multi-level relation payloads and query caching are
available through application composition with SeaORM.

Bulk inserts are transactional. PostgreSQL and MySQL lock the scoped row during
updates, replacements, deletion, and recovery. The service uses SeaORM's async
connection pool across Tokio tasks.

Run the SQLite, PostgreSQL, MySQL, and MongoDB suites from the root with
`./scripts/Test-CrudDatabases.ps1`.
