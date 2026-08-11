# Changelog

## 0.2.0

- Rebuilt Cinder as a purpose-built Aftermath Perpetuals V2 terminal client.
- Added native market, price, statistics, order-book, candle, and multiplexed stream support.
- Added reconnect-time REST resynchronization and a read-only market terminal UI.
- Added optional read-only Sui wallet account, position, collateral, and pending-order views.
- Added periodic live refreshes for mark prices and 24-hour statistics.
- Hardened subscription acknowledgement, socket liveness, monotonic order-book updates, stale-event rejection, task failures, and container builds.
