-- The migration fills each name in creation order before making it NOT NULL.
ALTER TABLE host_knowledge_libraries ADD COLUMN git_name text UNIQUE;
