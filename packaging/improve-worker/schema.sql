-- DRAFT D1 schema for the "help improve" receiver (worker.js). Not deployed.
-- Aggregate counts only: no row per upload, no IP, no time finer than the ISO week of receipt.
-- Read results ONLY through the *_public views: they hide every count under 5 (k-threshold).

CREATE TABLE IF NOT EXISTS corrections (
  week    TEXT NOT NULL,              -- e.g. 2026-W46 (receipt)
  app     TEXT NOT NULL,              -- app version
  readers TEXT NOT NULL,              -- known reader ids, comma-separated, sorted
  script  TEXT NOT NULL CHECK (script IN ('arabic-indic', 'western', 'latin', 'arabic')),
  kind    TEXT NOT NULL CHECK (kind IN ('amount', 'date', 'serial', 'text-token')),
  layout  TEXT NOT NULL CHECK (layout IN ('statement', 'ledger', 'invoice', 'table', 'other')),
  cols    TEXT NOT NULL CHECK (cols IN ('0', '1-3', '4-6', '7-9', '10+')),
  pages   TEXT NOT NULL CHECK (pages IN ('1', '2-5', '6-20', '21+')),
  n       INTEGER NOT NULL CHECK (n > 0),
  PRIMARY KEY (week, app, readers, script, kind, layout, cols, pages)
);

CREATE TABLE IF NOT EXISTS confusions (
  week       TEXT NOT NULL,
  app        TEXT NOT NULL,
  readers    TEXT NOT NULL,
  script     TEXT NOT NULL CHECK (script IN ('arabic-indic', 'western', 'latin', 'arabic')),
  kind       TEXT NOT NULL CHECK (kind IN ('amount', 'date', 'serial', 'text-token')),
  read_char  TEXT NOT NULL CHECK (length(read_char) = 1),
  fixed_char TEXT NOT NULL CHECK (length(fixed_char) = 1 AND fixed_char <> read_char),
  n          INTEGER NOT NULL CHECK (n > 0),
  PRIMARY KEY (week, app, readers, script, kind, read_char, fixed_char)
);

-- The daily global cap: uploads accepted per UTC day.
CREATE TABLE IF NOT EXISTS daily (
  day     TEXT PRIMARY KEY,           -- YYYY-MM-DD
  uploads INTEGER NOT NULL
);

-- Batch ids already stored (a retried upload is answered without storing it twice); deleted
-- after 8 days. A batch id is random per upload and says nothing about the PC.
CREATE TABLE IF NOT EXISTS batches (
  batch TEXT PRIMARY KEY CHECK (length(batch) = 32),
  day   TEXT NOT NULL
);

-- k-threshold: only combinations counted at least 5 times in a week are shown.
CREATE VIEW IF NOT EXISTS corrections_public AS
  SELECT week, app, readers, script, kind, layout, cols, pages, n FROM corrections WHERE n >= 5;
CREATE VIEW IF NOT EXISTS confusions_public AS
  SELECT week, app, readers, script, kind, read_char, fixed_char, n FROM confusions WHERE n >= 5;
