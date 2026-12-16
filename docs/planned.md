<!-- diataxis: reference -->

# Planned work

Every command in `ks --help` works. This page lists what is planned and not built yet.

## Powers and the confirmation prompt

The prompt that [`ks add`, `ks update` and `ks sync`](manage-packages.md#confirm-hooks-and-mcp-servers) show before installing a hook or an MCP server works today. It lists each part, says what its publisher says it needs, and says that nothing enforces those declarations. Enforcing them with a sandbox is planned and is not available yet.
