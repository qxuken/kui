-- Prototype. The main database can be restored independently of the witness.
-- Both files must use rollback journals for atomic commits across ATTACH.
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS main.receipt_head (
    slot INTEGER PRIMARY KEY CHECK(slot=1), head INTEGER NOT NULL,
    floor INTEGER NOT NULL, stamp TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS witness.observed_head (
    slot INTEGER PRIMARY KEY CHECK(slot=1), stamp TEXT NOT NULL
);
-- Bootstrap only if BOTH are empty. One missing side is a broken lineage.
CREATE TEMP TABLE fresh AS SELECT 1 AS ok
 WHERE NOT EXISTS(SELECT 1 FROM receipt_head)
   AND NOT EXISTS(SELECT 1 FROM observed_head);
INSERT INTO receipt_head SELECT 1, coalesce((SELECT max(seq) FROM operation_receipts),0),
    0, lower(hex(randomblob(16))) FROM fresh;
INSERT INTO observed_head SELECT slot, stamp FROM receipt_head WHERE EXISTS(SELECT 1 FROM fresh);
CREATE TEMP VIEW receipt_window AS
 SELECT head, floor, stamp IS NOT (SELECT stamp FROM observed_head) AS rollback
 FROM receipt_head UNION ALL SELECT 0,0,1 WHERE NOT EXISTS(SELECT 1 FROM receipt_head);
-- A separate sequence tracks *all* durable transitions, including quote changes.
-- The client can prove that its last observation belongs to this recent branch.
CREATE TABLE IF NOT EXISTS main.continuity (
    position INTEGER PRIMARY KEY, stamp TEXT NOT NULL
);
INSERT INTO continuity SELECT 1,stamp FROM receipt_head
 WHERE NOT EXISTS(SELECT 1 FROM continuity);
CREATE TEMP TRIGGER advance_history AFTER UPDATE OF stamp ON main.receipt_head BEGIN
    INSERT INTO continuity(stamp) VALUES(NEW.stamp);
    DELETE FROM continuity WHERE position <= (SELECT max(position)-64 FROM continuity);
END;
CREATE TEMP TRIGGER record_decision AFTER INSERT ON main.operation_receipts BEGIN
    SELECT CASE WHEN (SELECT rollback FROM receipt_window) OR
      NEW.seq != (SELECT head+1 FROM receipt_head)
      THEN RAISE(ABORT, 'receipt history unavailable') END;
    UPDATE receipt_head SET head=NEW.seq, stamp=lower(hex(randomblob(16)));
    UPDATE observed_head SET stamp=(SELECT stamp FROM receipt_head);
    UPDATE receipt_head SET floor=max(floor,head-@LIMIT@);
    DELETE FROM operation_receipts WHERE seq <= (SELECT floor FROM receipt_head);
END;
-- Reducing the limit at restart must never reopen an already retired range.
UPDATE receipt_head SET floor=head-@LIMIT@, stamp=lower(hex(randomblob(16)))
 WHERE floor<head-@LIMIT@ AND NOT (SELECT rollback FROM receipt_window);
UPDATE observed_head SET stamp=(SELECT stamp FROM receipt_head) WHERE changes()=1;
DELETE FROM operation_receipts WHERE seq <= (SELECT floor FROM receipt_head)
 AND NOT (SELECT rollback FROM receipt_window);
COMMIT;
