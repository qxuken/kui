CREATE TABLE IF NOT EXISTS operation_receipts (
    seq INTEGER PRIMARY KEY,
    scope TEXT NOT NULL,
    actor TEXT NOT NULL,
    op TEXT NOT NULL CHECK(length(op) BETWEEN 1 AND 80),
    intent TEXT NOT NULL,
    receipt TEXT NOT NULL,
    CHECK(json_extract(receipt, '$.op') IS op),
    CHECK(json_extract(receipt, '$.actor') IS actor),
    CHECK(json_extract(receipt, '$.scope') IS scope),
    CHECK(json_type(receipt, '$.revision') IS 'integer'),
    CHECK(coalesce(json_extract(receipt, '$.decision'), '') IN ('accepted','rejected')),
    UNIQUE(scope, actor, op)
);
INSERT INTO operation_receipts(seq,scope, actor, op, intent, receipt)
VALUES ((SELECT head+1 FROM receipt_head),:scope, :actor, :op, :intent, :receipt);
SELECT intent, receipt FROM operation_receipts
WHERE scope = :scope AND actor = :actor AND op = :op;
