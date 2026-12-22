-- AWD-340: a sheet's chart can summarize its block first, as a pivot table
-- does: rows grouped by one column, across a second, with a sum, count,
-- average, min or max of a third.
--
-- 1. `summary` holds that definition ({"by", "across", "measure", "value"},
--    columns named by header or letter). NULL draws the block as it is.
-- 2. `table` joins the styles: a summary shown as rows and columns.

ALTER TABLE sheet_charts
    ADD COLUMN summary JSONB CHECK (summary IS NULL OR jsonb_typeof(summary) = 'object');

ALTER TABLE sheet_charts DROP CONSTRAINT sheet_charts_style_check;
ALTER TABLE sheet_charts
    ADD CONSTRAINT sheet_charts_style_check
        CHECK (style IN ('bar', 'line', 'donut', 'number', 'table'));
