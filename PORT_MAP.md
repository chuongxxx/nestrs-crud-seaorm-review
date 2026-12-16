# CRUD SeaORM Port Map

Source baseline is e-polaris `libs/packages/crud-typeorm`.

| Upstream file | Rust file | Status |
| --- | --- | --- |
| `src/index.ts` | `src/index.rs` / `src/lib.rs` | Public exports ported |
| `src/typeorm-crud.service.ts` | `src/seaorm_crud_service.rs` | CRUD service ported to SeaORM-backed entity/query APIs |

## TypeORM To SeaORM Translation

- TypeORM `Repository<T>` is represented by `DatabaseConnection` plus `EntityTrait`.
- TypeORM `SelectQueryBuilder<T>` is represented by `SeaOrmCrudQuery<E>` wrapping SeaORM `Select<E>` builders.
- TypeORM relation joins are represented by configured SeaORM `RelationDef` values.
- TypeORM soft-delete behavior is represented by a configured nullable SeaORM column and delete marker value.
