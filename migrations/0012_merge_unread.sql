-- The unread digest a batch was handed out with (setting `merge_unread`): its
-- stories go into the digest written for this batch.
ALTER TABLE batches ADD COLUMN previous_digest_id INTEGER REFERENCES digests(id) ON DELETE SET NULL;
