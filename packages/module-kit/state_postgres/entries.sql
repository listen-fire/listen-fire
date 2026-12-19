select entry_key, entry_value, next_cursor from {schema}.entries_v1($1::text, $2::text, $3::text, $4::text, $5::text)
