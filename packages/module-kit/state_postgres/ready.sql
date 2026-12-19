select to_regclass('{schema}.module_state') is not null
  and to_regclass('{schema}.module_state_place_idx') is not null
  and to_regclass('{schema}.module_state_usage') is not null
  and to_regclass('{schema}.module_state_usage_module_idx') is not null
  and (select count(*) from pg_attribute a where a.attrelid = to_regclass('{schema}.module_state') and a.attnum > 0 and not a.attisdropped
    and (a.attname::text, format_type(a.atttypid, a.atttypmod)) in (('tenant', 'text'), ('state_id', 'text'), ('module', 'text'), ('key', 'text'), ('value', 'text'), ('place', 'bigint'))) = 6
  and (select count(*) from pg_attribute a where a.attrelid = to_regclass('{schema}.module_state_usage') and a.attnum > 0 and not a.attisdropped
    and (a.attname::text, format_type(a.atttypid, a.atttypmod)) in (('tenant', 'text'), ('state_id', 'text'), ('module', 'text'), ('keys', 'bigint'), ('bytes', 'bigint'), ('next_place', 'bigint'))) = 6
  and to_regprocedure('{schema}.write_v1(text, text, text, text, text, boolean, text, bigint, bigint, bigint, bigint, text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.delete_state_v1(text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.delete_module_v1(text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.entries_v1(text, text, text, text, text)') is not null as ready
