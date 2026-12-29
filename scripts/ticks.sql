SET threads = 2;
SET memory_limit = '1GB';

CREATE OR REPLACE TEMP VIEW snapshots AS
SELECT * FROM read_parquet('trade_date=*/snapshots.parquet', hive_partitioning = true);

CREATE OR REPLACE TEMP MACRO tick_minutes(first_day, last_day) AS TABLE
WITH samples AS (
    SELECT trade_date, symbol, quote_time, price, cum_volume, cum_amount,
           (bid_qty_1 - ask_qty_1) / nullif(bid_qty_1 + ask_qty_1, 0) AS imbalance,
           date_diff('second', lag(quote_time) OVER series, quote_time) AS elapsed,
           cum_volume - lag(cum_volume) OVER series AS delta_volume,
           cum_amount - lag(cum_amount) OVER series AS delta_amount
    FROM snapshots
    WHERE trade_date BETWEEN first_day::DATE AND last_day::DATE
    WINDOW series AS (PARTITION BY trade_date, symbol, quote_time >= TIME '13:00:00'
                      ORDER BY quote_time)
)
SELECT trade_date, symbol,
       date_trunc('minute', trade_date + quote_time) AS minute_start,
       arg_min(price, quote_time) AS open, max(price) AS high, min(price) AS low,
       arg_max(price, quote_time) AS close,
       (sum(delta_volume) FILTER (elapsed <= 9 AND delta_volume >= 0))::BIGINT AS volume,
       sum(delta_amount) FILTER (elapsed <= 9 AND delta_amount >= 0) AS amount,
       avg(imbalance) AS imbalance, count(*) AS samples,
       count(*) FILTER (elapsed > 9) AS gaps,
       count(*) FILTER (delta_volume < 0 OR delta_amount < 0) AS resets
FROM samples
GROUP BY trade_date, symbol, minute_start;

CREATE OR REPLACE TEMP MACRO tick_ranking(first_day, last_day) AS TABLE
WITH daily AS (
    SELECT trade_date, symbol, min(quote_time) AS first_time, max(quote_time) AS last_time,
           count(*) AS samples,
           round((arg_max(price, quote_time) / nullif(arg_max(prev_close, quote_time), 0) - 1) * 100, 4) AS return_pct
    FROM snapshots
    WHERE trade_date BETWEEN first_day::DATE AND last_day::DATE
    GROUP BY trade_date, symbol
)
SELECT *, dense_rank() OVER (PARTITION BY trade_date ORDER BY return_pct DESC) AS position
FROM daily WHERE return_pct IS NOT NULL;
