do $setup$
begin
  -- Every lock setup waits on, the advisory lock among them, is given up after
  -- 2 seconds (55P03): a module's call waits on setup, and holds its turn meanwhile.
  perform set_config('lock_timeout', '2s', true);
  -- Processes that start at once take turns here; each makes only what is still missing.
  perform pg_advisory_xact_lock(hashtext('lf-module-state:{schema}'));
  -- A size is the UTF-8 bytes of a key and its value (octet_length), as listen-fire counts it.
  if (select pg_encoding_to_char(encoding) from pg_database where datname = current_database()) <> 'UTF8' then
    raise exception 'module state needs a database whose encoding is UTF8: a size is counted in UTF-8 bytes';
  end if;
  create schema if not exists {schema};
  create table if not exists {schema}.module_state (
    tenant text not null,
    state_id text not null,
    module text not null,
    key text not null,
    value text not null,
    place bigint not null,
    primary key (tenant, state_id, module, key)
  );
  -- A table of this name made by something else would read ready by its name alone.
  if (select count(*) from pg_attribute a where a.attrelid = to_regclass('{schema}.module_state') and a.attnum > 0 and not a.attisdropped
    and (a.attname::text, format_type(a.atttypid, a.atttypmod)) in (('tenant', 'text'), ('state_id', 'text'), ('module', 'text'), ('key', 'text'), ('value', 'text'), ('place', 'bigint'))) <> 6 then
    raise exception using errcode = 'LFS01', message = 'module state cannot use the table {schema}.module_state: it lacks the columns module state keeps; drop it, or give postgresModuleState another schema';
  end if;
  -- Only when missing: CREATE INDEX takes a lock on its table even when the
  -- index is there, and a setup running beside writes would deadlock them.
  if to_regclass('{schema}.module_state_place_idx') is null then
    create index module_state_place_idx on {schema}.module_state (tenant, state_id, module, place);
  end if;
  create table if not exists {schema}.module_state_usage (
    tenant text not null,
    state_id text not null,
    module text not null,
    keys bigint not null,
    bytes bigint not null,
    next_place bigint not null,
    primary key (tenant, state_id, module)
  );
  if (select count(*) from pg_attribute a where a.attrelid = to_regclass('{schema}.module_state_usage') and a.attnum > 0 and not a.attisdropped
    and (a.attname::text, format_type(a.atttypid, a.atttypmod)) in (('tenant', 'text'), ('state_id', 'text'), ('module', 'text'), ('keys', 'bigint'), ('bytes', 'bigint'), ('next_place', 'bigint'))) <> 6 then
    raise exception using errcode = 'LFS01', message = 'module state cannot use the table {schema}.module_state_usage: it lacks the columns module state keeps; drop it, or give postgresModuleState another schema';
  end if;
  if to_regclass('{schema}.module_state_usage_module_idx') is null then
    create index module_state_usage_module_idx on {schema}.module_state_usage (tenant, module);
  end if;

  if to_regprocedure('{schema}.write_v1(text, text, text, text, text, boolean, text, bigint, bigint, bigint, bigint, text, text, bigint, bigint)') is null then
    -- One write: the state's usage row is locked before the key is read, so
    -- every writer of the state takes its turn, and the limits are checked
    -- in Rust's order in the same transaction that writes. A refusal, a
    -- mismatch and a removal of nothing roll back, so they change nothing.
    create procedure {schema}.write_v1(
      p_tenant text, p_state_id text, p_module text, p_key text, p_value text, p_conditional boolean, p_expected text,
      p_state_keys bigint, p_state_bytes bigint, p_module_bytes bigint, p_tenant_bytes bigint,
      inout answer text, inout held text, inout would_keys bigint, inout would_bytes bigint)
    language plpgsql as $write$
    declare
      had_keys bigint;
      had_bytes bigint;
      first_place bigint;
      grown bigint;
      total bigint;
    begin
      -- Postgres refuses this inside a transaction the caller opened (2D000),
      -- which would hold the row lock below until the caller commits.
      commit;
      set transaction isolation level read committed;
      perform set_config('lock_timeout', '2s', true);
      -- An upsert locks the row whether it made it or found it, and waits out a delete under way.
      insert into {schema}.module_state_usage as u (tenant, state_id, module, keys, bytes, next_place)
        values (p_tenant, p_state_id, p_module, 0, 0, 1)
        on conflict (tenant, state_id, module) do update set next_place = u.next_place
        returning u.keys, u.bytes, u.next_place into had_keys, had_bytes, first_place;
      select s.value into held from {schema}.module_state s
        where s.tenant = p_tenant and s.state_id = p_state_id and s.module = p_module and s.key = p_key;
      if p_conditional and (held collate "C") is distinct from (p_expected collate "C") then
        answer := 'changed';
        rollback;
        return;
      end if;
      if p_value is null then
        answer := 'written';
        if held is null then
          rollback;
          return;
        end if;
        delete from {schema}.module_state s
          where s.tenant = p_tenant and s.state_id = p_state_id and s.module = p_module and s.key = p_key;
        update {schema}.module_state_usage u set keys = had_keys - 1, bytes = had_bytes - octet_length(p_key) - octet_length(held)
          where u.tenant = p_tenant and u.state_id = p_state_id and u.module = p_module;
        held := null;
        return;
      end if;
      would_keys := had_keys + case when held is null then 1 else 0 end;
      would_bytes := had_bytes - coalesce(octet_length(p_key) + octet_length(held), 0) + octet_length(p_key) + octet_length(p_value);
      if would_keys > p_state_keys or would_bytes > p_state_bytes then
        answer := 'state';
        held := null;
        rollback;
        return;
      end if;
      grown := would_bytes - had_bytes;
      if grown > 0 then
        -- Sums, not locked: two states written at once may each pass a total by one value, as in listen-fire.
        select coalesce(sum(u.bytes), 0) + grown into total from {schema}.module_state_usage u where u.tenant = p_tenant and u.module = p_module;
        if total > p_module_bytes then
          answer := 'module';
          held := null;
          would_keys := null;
          would_bytes := total;
          rollback;
          return;
        end if;
        select coalesce(sum(u.bytes), 0) + grown into total from {schema}.module_state_usage u where u.tenant = p_tenant;
        if total > p_tenant_bytes then
          answer := 'tenant';
          held := null;
          would_keys := null;
          would_bytes := total;
          rollback;
          return;
        end if;
      end if;
      insert into {schema}.module_state (tenant, state_id, module, key, value, place)
        values (p_tenant, p_state_id, p_module, p_key, p_value, first_place)
        on conflict (tenant, state_id, module, key) do update set value = excluded.value;
      update {schema}.module_state_usage u
        set keys = would_keys, bytes = would_bytes, next_place = u.next_place + case when held is null then 1 else 0 end
        where u.tenant = p_tenant and u.state_id = p_state_id and u.module = p_module;
      answer := 'written';
      held := null;
      would_keys := null;
      would_bytes := null;
    end
    $write$;
  end if;

  if to_regprocedure('{schema}.delete_state_v1(text, text, bigint, bigint)') is null then
    -- Every module's keys and usage rows under one state id.
    create procedure {schema}.delete_state_v1(p_tenant text, p_state_id text, inout deleted_keys bigint, inout deleted_states bigint)
    language plpgsql as $delete_state$
    declare
      locked text[];
    begin
      commit;
      set transaction isolation level read committed;
      perform set_config('lock_timeout', '2s', true);
      -- Lock each usage row there is, in one order every delete takes, so
      -- each writer of these states has committed or waits for this delete.
      locked := array(select u.module from {schema}.module_state_usage u
        where u.tenant = p_tenant and u.state_id = p_state_id order by u.state_id, u.module for update);
      -- One statement, so one snapshot, and only the states locked above: no
      -- writer can change them now. A state whose usage row was made after
      -- the lock is left whole, its row and its keys, for a later delete.
      with gone_keys as (
        delete from {schema}.module_state s
        where s.tenant = p_tenant and s.state_id = p_state_id and s.module = any(locked) returning 1
      ), gone_states as (
        delete from {schema}.module_state_usage u
        where u.tenant = p_tenant and u.state_id = p_state_id and u.module = any(locked) returning 1
      )
      select (select count(*) from gone_keys), (select count(*) from gone_states) into deleted_keys, deleted_states;
    end
    $delete_state$;
  end if;

  if to_regprocedure('{schema}.delete_module_v1(text, text, bigint, bigint)') is null then
    -- Every state id's keys and usage rows of one module.
    create procedure {schema}.delete_module_v1(p_tenant text, p_module text, inout deleted_keys bigint, inout deleted_states bigint)
    language plpgsql as $delete_module$
    declare
      locked text[];
    begin
      commit;
      set transaction isolation level read committed;
      perform set_config('lock_timeout', '2s', true);
      -- As delete_state_v1, in the same order of rows.
      locked := array(select u.state_id from {schema}.module_state_usage u
        where u.tenant = p_tenant and u.module = p_module order by u.state_id, u.module for update);
      with gone_keys as (
        delete from {schema}.module_state s
        where s.tenant = p_tenant and s.module = p_module and s.state_id = any(locked) returning 1
      ), gone_states as (
        delete from {schema}.module_state_usage u
        where u.tenant = p_tenant and u.module = p_module and u.state_id = any(locked) returning 1
      )
      select (select count(*) from gone_keys), (select count(*) from gone_states) into deleted_keys, deleted_states;
    end
    $delete_module$;
  end if;

  if to_regprocedure('{schema}.entries_v1(text, text, text, text, text)') is null then
    -- One page of a listing: keys under the prefix in the order first
    -- written, after the cursor's place, up to 1048576 bytes unless the first
    -- entry alone is larger. A last row with no key carries the cursor of the
    -- next page, when there is one.
    create function {schema}.entries_v1(p_tenant text, p_state_id text, p_module text, p_prefix text, p_after text)
    returns table (entry_key text, entry_value text, next_cursor text)
    language plpgsql volatile as $entries$
    declare
      after_place bigint;
      page_bytes bigint := 0;
      given integer := 0;
      last_place bigint;
      entry record;
    begin
      if p_after is null then
        after_place := 0;
      else
        -- As Rust's parse::<i64>: a sign, decimal digits, in range. Postgres's
        -- own cast would take ' 5', '1_000' and '0x10' as well.
        if p_after ~ '^[+-]?[0-9]+$' then
          if p_after::numeric between -9223372036854775808 and 9223372036854775807 then
            after_place := p_after::bigint;
          end if;
        end if;
        if after_place is null then
          raise exception using errcode = 'LFC01', message = format('"%s" is not a cursor this module state gave', p_after);
        end if;
      end if;
      for entry in
        select s.place, s.key, s.value from {schema}.module_state s
        where s.tenant = p_tenant and s.state_id = p_state_id and s.module = p_module and s.place > after_place
          and left(s.key, char_length(p_prefix)) = p_prefix
        order by s.place
      loop
        if given > 0 and page_bytes + octet_length(entry.key) + octet_length(entry.value) > 1048576 then
          entry_key := null;
          entry_value := null;
          next_cursor := last_place::text;
          return next;
          return;
        end if;
        page_bytes := page_bytes + octet_length(entry.key) + octet_length(entry.value);
        given := given + 1;
        last_place := entry.place;
        entry_key := entry.key;
        entry_value := entry.value;
        next_cursor := null;
        return next;
      end loop;
    end
    $entries$;
  end if;
end
$setup$
