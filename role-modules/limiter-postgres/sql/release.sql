with mine as (select key from {s}.limits where held ? $1 order by key collate "C" for update)
update {s}.limits l set held = l.held - $1 from mine where l.key = mine.key
