with wait as (select set_config('lock_timeout', '0', true)),
mine as (select key from {s}.limits l, wait where held ? $1 order by key collate "C" for update of l)
update {s}.limits l set held = l.held - $1 from mine where l.key = mine.key
