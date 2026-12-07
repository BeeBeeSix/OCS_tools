<img width="1054" height="284" alt="image" src="https://github.com/user-attachments/assets/d3ee8e37-6f84-4982-818d-b92af0eee77b" />
OpenCADStudio core: 8 files changed (7 modified, 1 new)

File	Change	Which patch

src/app/civil_query.rs	adds the civil_alignment read op (about 160 lines)	read

src/app/automation.rs	adds civil_alignment to the read-op list and a match arm	read

src/mcp.rs	adds civil_alignment to the read-op list, and civil_alignment_write to EXECUTE_OPS	read and write

src/mcp_ops.rs	adds civil_alignment to the read list, plus the CIVIL_ALIGNMENT_WRITE definition and its entry in the op table	read and write

src/app/control/mod.rs	adds civil_alignment to the read-op match, plus mod civil_write; and the dispatch arm	read and write

src/app/record_api.rs	adds civil_alignment_write to the capabilities map	write

src/app/civil.rs	one line: next_name made visible to the new module	write

src/app/control/civil_write.rs	new file, the write handler (about 150 lines)	write
