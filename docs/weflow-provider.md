# Legacy WeFlow research note

This document is retained only as historical research context. **wxflow no longer uses WeFlow CLI as a runtime provider or product dependency.** The desktop application must not ask users to install, configure, start, or pay for WeFlow CLI.

The implementation direction is a wxflow-owned WeChat data engine:

1. Discover local WeChat account directories and inventory database files.
2. Identify database formats and versions without changing source files.
3. Implement an independently maintained, read-only database access layer.
4. Decode contacts, sessions, messages and media into wxflow's SourceAdapter model.
5. Maintain per-account incremental synchronization and evidence provenance.

External projects and public format documentation may be studied for interoperability research. Do not copy code or binaries with incompatible licenses. In particular, no WeFlow CLI executable, helper, HTTP API, or source code is part of wxflow's runtime.

Current implementation status is documented in `README.md` and `docs/wechat-native-engine.md`.
