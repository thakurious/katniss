-- A5: the embedder's name per vector. A vector from another model is stale and is made again (PLAN §1.8).
ALTER TABLE chunk_vecs ADD COLUMN model TEXT;
