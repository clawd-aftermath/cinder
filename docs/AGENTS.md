# Contributor Notes

- Use only native Aftermath Perpetuals V2 endpoints under `/api/perpetuals/*`.
- Preserve exact `"...n"` serialization for native BigInt fields.
- After every stream reconnect, replace local state from REST before applying updates.
- Keep private-key handling, transaction signing, and trading behind an explicit future milestone and threat review; public-address account reads remain read-only.
- Unit tests must use synthetic captured-shape fixtures, never a live network.
