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
Configure a nullable deletion column with `with_soft_delete` to exclude
tombstones by default. Turn on `query.soft_delete` on a route to use the
configured marker instead of hard deletion and accept `includeDeleted=1`.

## Database integration tests

Run the crate tests and the in-memory SQLite fixture:

```sh
cargo test --locked
```

The PostgreSQL and MySQL fixtures create tables and insert sample data. Use a
fresh, disposable database for each run, never an existing application database:

```sh
CRUD_TEST_POSTGRES='postgres://user:password@127.0.0.1:5432/crud_fixture' \
  cargo test --locked --test database postgres_crud -- --ignored --exact

CRUD_TEST_MYSQL='mysql://user:password@127.0.0.1:3306/crud_fixture' \
  cargo test --locked --test database mysql_crud -- --ignored --exact
```

GitHub Actions runs all three suites against SQLite, PostgreSQL 17, and Oracle
MySQL 8.4. MongoDB is not a SeaORM backend and is not supported by this crate.

## Maintainer releases

The release workflow runs the same checks as pull requests. On the upstream
`main` branch it skips versions already present in the crates.io index, including
yanked versions. For a new version it also verifies `cargo publish --locked
--dry-run`. Configure crates.io Trusted Publishing for this repository,
`release.yml`, and the GitHub environment `crates-io`. No long-lived token is required.

### Timestamp soft deletion

For an optional DateTimeWithTimeZone column, configure either service once.
Each delete operation computes one UTC instant for all matching rows. A later
operation uses a fresh instant. Recovery clears the marker. Transactions and
read connections retain the configuration.

~~~rust,ignore
let service = BaseCrudService::new(connection, metadata)
    .with_soft_delete_timestamp(record::Column::DeletedAt);
~~~

Keep using SeaOrmCrudMetadata::with_soft_delete for fixed markers such as
integer flags. The HTTP delete route still requires query.soft_delete to be enabled.

### Typed domain stores

`BaseCrudService::find_one_by` and `find_and_count_by` accept SeaORM
conditions, with explicit tenant and visibility scopes. The latter
counts before applying ordering, limit and offset. Both honor the read
connection and transaction. `update_by_returning` returns all affected
models from a single write statement. It rejects backends that do not
support RETURNING before executing a write. These APIs accept trusted
application conditions, not raw client filters.

### Injected repository

Enable `native-http`, import `SeaModule::forFeature::<Entity>(None)` in the
provider's owning module and inject `#[InjectRepository(Entity)] rows:
Arc<nest_sea::Repository<Entity>>`. Construct the base service once with
`BaseCrudService::from_repository(&rows)`. Use `.into_http()` for
`NativeCrudService<HttpError>`. For custom aliases or soft-delete metadata
use `BaseCrudService::new` with explicit metadata before conversion.
