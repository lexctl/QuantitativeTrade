{setup}
CREATE TEMP VIEW snapshots AS {data};
CREATE TEMP TABLE daily AS
WITH ordered AS (
    SELECT trade_date, symbol, quote_time, price, prev_close, cum_amount,
           (bid_qty_1 - ask_qty_1) / nullif(bid_qty_1 + ask_qty_1, 0) AS book,
           date_diff('second', lag(quote_time) OVER (
               PARTITION BY trade_date, symbol, quote_time >= TIME '13:00:00'
               ORDER BY quote_time), quote_time) AS elapsed
    FROM snapshots
)
SELECT symbol, trade_date, count(*) AS samples, max(quote_time) AS last_time,
       count(*) FILTER (elapsed > 9) AS gaps,
       arg_max(price,quote_time)::DOUBLE AS price_last,
       (arg_max(price,quote_time) / nullif(arg_max(prev_close,quote_time),0) - 1) * 100 AS change_pct,
       (max(price)-min(price)) / nullif(arg_max(prev_close,quote_time),0) * 100 AS amplitude_pct,
       arg_max(cum_amount,quote_time)::DOUBLE AS amount, avg(book) AS imbalance,
       (arg_max(price,quote_time) / nullif(arg_min(price,quote_time),0) - 1) AS observed_return,
       dense_rank() OVER (ORDER BY trade_date) AS session_num,
       (starts_with(symbol,'sh5') OR starts_with(symbol,'sz15')) AS is_etf
FROM ordered GROUP BY symbol, trade_date;

WITH universe AS (
    SELECT *, {factor} AS value FROM daily WHERE {kind}
), paired AS (
    SELECT prior.trade_date, prior.value AS signal_value, following.observed_return AS outcome
    FROM universe prior JOIN universe following
      ON prior.symbol=following.symbol AND following.session_num=prior.session_num+1
    WHERE prior.value IS NOT NULL AND following.observed_return IS NOT NULL
      AND following.samples >= 2 AND prior.samples >= 2
      AND following.trade_date < DATE '{unfinished}'
), ranks AS (
    SELECT trade_date,
           rank() OVER (PARTITION BY trade_date ORDER BY signal_value)
             + (count(*) OVER (PARTITION BY trade_date,signal_value)-1)/2 AS signal_rank,
           rank() OVER (PARTITION BY trade_date ORDER BY outcome)
             + (count(*) OVER (PARTITION BY trade_date,outcome)-1)/2 AS outcome_rank
    FROM paired
), correlations AS (
    SELECT trade_date, corr(signal_rank,outcome_rank) AS ic FROM ranks
    GROUP BY trade_date HAVING count(*)>=3
), stats AS (
    SELECT avg(ic) AS rank_ic, count(*) AS ic_days FROM correlations WHERE isfinite(ic)
), scores AS (
    SELECT symbol, avg(value) AS score, count(value) AS days,
           sum(samples)::BIGINT AS samples, sum(gaps)::BIGINT AS gaps
    FROM universe GROUP BY symbol
), candidates AS (
    SELECT symbol, '' AS name, scores.days, score, last_time, price_last AS price,
           change_pct, imbalance, amount, amplitude_pct, scores.samples, scores.gaps,
           count(*) OVER () AS eligible
    FROM universe JOIN scores USING(symbol)
    WHERE trade_date=DATE '{last}' AND value IS NOT NULL AND isfinite(score)
)
SELECT candidates.*, stats.*, (SELECT sum(samples)::BIGINT FROM universe) AS samples_total
FROM candidates CROSS JOIN stats ORDER BY score DESC, symbol LIMIT {limit};
