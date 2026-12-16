use crud::PreparedCrudRequest;
use crud_request::{ParamOption, ParamOptionType, QuerySort, QuerySortOperator};

use crate::{
    CreateOneRouteOptions, CrudRequest, CrudRequestOptions, DeleteOneRouteOptions, JoinOption,
    QueryOptions, RecoverOneRouteOptions, ReplaceOneRouteOptions, RoutesOptions,
    UpdateOneRouteOptions,
};

impl From<PreparedCrudRequest> for CrudRequest {
    fn from(request: PreparedCrudRequest) -> Self {
        let options = request.options;
        let query = options.query;
        let routes = options.routes;
        Self {
            parsed: request.parsed,
            options: CrudRequestOptions {
                query: QueryOptions {
                    allow: query.allow,
                    exclude: query.exclude,
                    persist: query.persist,
                    sort: query
                        .sort
                        .into_iter()
                        .map(|sort| QuerySort {
                            field: sort.field,
                            order: match sort.order {
                                crud::QuerySortOrder::Asc => QuerySortOperator::ASC,
                                crud::QuerySortOrder::Desc => QuerySortOperator::DESC,
                            },
                        })
                        .collect(),
                    join: query
                        .join
                        .into_iter()
                        .map(|(name, join)| {
                            (
                                name,
                                JoinOption {
                                    alias: join.alias,
                                    allow: join.allow,
                                    eager: join.eager,
                                    exclude: join.exclude,
                                    persist: join.persist,
                                    select: join.select,
                                    required: join.required,
                                },
                            )
                        })
                        .collect(),
                    limit: query.limit,
                    max_limit: query.max_limit,
                    cache: query.cache,
                    always_paginate: query.always_paginate,
                    soft_delete: query.soft_delete,
                },
                routes: RoutesOptions {
                    create_one_base: CreateOneRouteOptions {
                        return_shallow: routes.create_one_base.return_shallow,
                    },
                    update_one_base: UpdateOneRouteOptions {
                        allow_params_override: routes.update_one_base.allow_params_override,
                        return_shallow: routes.update_one_base.return_shallow,
                    },
                    replace_one_base: ReplaceOneRouteOptions {
                        allow_params_override: routes.replace_one_base.allow_params_override,
                        return_shallow: routes.replace_one_base.return_shallow,
                    },
                    delete_one_base: DeleteOneRouteOptions {
                        return_deleted: routes.delete_one_base.return_deleted,
                    },
                    recover_one_base: RecoverOneRouteOptions {
                        return_recovered: routes.recover_one_base.return_recovered,
                    },
                },
                params: options
                    .params
                    .into_iter()
                    .map(|(name, option)| {
                        let field = Some(option.resolved_field(&name).to_owned());
                        let type_ = Some(match option.param_type {
                            Some(crud::ParamOptionType::Number) => ParamOptionType::Number,
                            Some(crud::ParamOptionType::Uuid) => ParamOptionType::Uuid,
                            _ => ParamOptionType::String,
                        });
                        (
                            name,
                            ParamOption {
                                field,
                                type_,
                                primary: Some(option.primary),
                                disabled: Some(option.disabled),
                            },
                        )
                    })
                    .collect(),
            },
        }
    }
}
