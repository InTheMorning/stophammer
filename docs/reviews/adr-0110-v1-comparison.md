# ADR 0110: The `/v1` Comparison Before The Deploy

Owner: [ADR 0110](../adr/0110-a-node-holds-a-set-of-medium-groups.md) §7.9
and §Verification. Task 010 of ADR 0110 gave the method. Release 0.24.0
holds the compared code.

## Method

The deploy keeps `NODE_MEDIUMS` unset, so the node holds music only. Two
binaries read two copies of the same backup. The same requests went to each
binary, and a script compared each answer. The script stayed in the
scratchpad, and the repository does not hold it.

## Result

The comparison ran on 2026-11-28 with the builds `e6b0533` and `77c5d76`, on
`backups/stophammer-20261127T155152Z.db`. Of 109 requests, 101 gave the same
answer. The ignored field is `meta.node_pubkey`, because each node has its own
key. The differences that §7.9 names:

- 3 publisher feeds leave `/v1`.
- 404 unresolved publisher items leave the link count.
- 9 items with no `medium` attribute give new rows.

## Operator Choices

- 2026-11-28: accept 18 new publisher link rows from items with the medium
  `musicL`. They follow from §7.1, because `musicL` is in the music group.
- 2026-11-28: accept the new field `medium_groups` of
  `/v1/node/capabilities`, and the new OpenAPI paths and schemas. The
  OpenAPI document also lists `/podcast/v1` paths on a node that holds only
  music (ADR 0110 §12, open point 5).
