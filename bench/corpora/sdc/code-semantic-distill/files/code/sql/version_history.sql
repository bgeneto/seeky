-- Tracks document versions and latest revisions.
-- Rastreia versões de documentos e revisões mais recentes.
CREATE VIEW version_history_summary AS
SELECT
    customer_id,
    COUNT(*) AS invoice_count,
    SUM(amount) AS total_amount
FROM invoices
WHERE amount > 0
GROUP BY customer_id;

CREATE VIEW version_history_details AS
SELECT
    invoice_id,
    customer_id,
    amount,
    created_at
FROM invoices
WHERE amount > 0
ORDER BY created_at DESC;
