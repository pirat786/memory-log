ALTER TABLE sync_link ADD COLUMN sync_clipboard INTEGER NOT NULL DEFAULT 0 CHECK (sync_clipboard IN (0, 1));
