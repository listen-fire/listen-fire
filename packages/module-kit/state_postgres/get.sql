select value from {schema}.module_state where tenant = $1::text and state_id = $2::text and module = $3::text and key = $4::text
