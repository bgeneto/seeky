-- Groups duplicate records by cluster.
-- Agrupa registos duplicados por cluster.
CREATE VIEW duplicate_clusters_summary AS
SELECT
    customer_id,
    COUNT(*) AS invoice_count,
    SUM(amount) AS total_amount
FROM invoices
WHERE amount > 0
GROUP BY customer_id;

CREATE VIEW duplicate_clusters_details AS
SELECT
    invoice_id,
    customer_id,
    amount,
    created_at
FROM invoices
WHERE amount > 0
ORDER BY created_at DESC;
