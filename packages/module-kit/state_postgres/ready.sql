select to_regclass('{schema}.module_state') is not null
  and to_regclass('{schema}.module_state_place_idx') is not null
  and to_regclass('{schema}.module_state_usage') is not null
  and to_regclass('{schema}.module_state_usage_module_idx') is not null
  and to_regprocedure('{schema}.write_v1(text, text, text, text, text, boolean, text, bigint, bigint, bigint, bigint, text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.delete_state_v1(text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.delete_module_v1(text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.entries_v1(text, text, text, text, text)') is not null as ready
