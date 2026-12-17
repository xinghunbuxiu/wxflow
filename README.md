# wxflow

wxflow is a local desktop assistant for WeChat conversations. It runs as a desktop application and exposes a local MCP service so a connected local AI client can organize, explain, search, and analyze conversation history.

The first milestone focuses on reliable local data access and conversation understanding. Message sending is intentionally out of scope for the initial release.

## Product goals

- Start the local service when the desktop application launches.
- Connect to a supported WeChat data source through an adapter.
- Expose conversation, contact, message, and analysis capabilities through MCP.
- Maintain durable, source-traceable customer profiles that evolve as new messages arrive.
- Identify customer needs, preferences, intent, commitments, and follow-up opportunities.
- Help prepare contextual, personalized follow-up messages. Sending is a later, separately designed capability.

## Initial scope

1. Desktop lifecycle and local service status.
2. WeChat data-source adapter boundary.
3. Local persistent storage and incremental synchronization.
4. MCP server and documented tool contracts.
5. Conversation summaries and customer memory.
6. Follow-up task suggestions and draft generation.

## Non-goals for the first milestone

- Sending messages or modifying WeChat conversations.
- Writing directly to WeChat's internal databases.
- Unverified real-time event or notification assumptions.
- Treating model-generated inferences as confirmed customer facts.

## Design principles

- Local-first: conversation data and derived customer memory remain on the user's machine by default.
- Read/write separation: source ingestion is separate from wxflow's own derived data.
- Provenance: every extracted fact or event should link back to source messages and timestamps.
- Incremental learning: new conversations update existing customer memory without erasing history.
- Human control: follow-up suggestions and message drafts do not send themselves.
- Adapter isolation: the product must not depend on one undocumented WeChat implementation.

## Project status

The repository is being initialized. The architecture and contracts will be established before selecting and implementing the desktop runtime and data-source integration.
