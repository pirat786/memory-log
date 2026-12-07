ALTER TABLE samples ADD COLUMN url TEXT NOT NULL DEFAULT '';
ALTER TABLE bookmarks ADD COLUMN url TEXT NOT NULL DEFAULT '';
ALTER TABLE sync_peer_samples ADD COLUMN url TEXT NOT NULL DEFAULT '';
ALTER TABLE sync_peer_bookmarks ADD COLUMN url TEXT NOT NULL DEFAULT '';
ALTER TABLE activity_settings ADD COLUMN record_urls INTEGER NOT NULL DEFAULT 1 CHECK (record_urls IN (0, 1));

CREATE TRIGGER sync_bookmark_updated AFTER UPDATE ON bookmarks BEGIN
    INSERT INTO sync_dirty VALUES (new.ts / 86400, 1)
    ON CONFLICT(day) DO UPDATE SET revision = revision + 1;
END;
