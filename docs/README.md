# Cinder

Cinder is a purpose-built, read-only terminal client for Aftermath Perpetuals V2 on Sui.

It uses the native `/api/perpetuals/*` HTTP surface and the multiplexed
`/api/perpetuals/ws/updates` stream. The current foundation provides:

- bulk discovery of mainnet USDC markets;
- static market metadata and live market state;
- index, mark, and mid prices plus 24-hour statistics;
- aggregated L2 order books;
- candle history and streaming candle updates;
- reconnect with mandatory REST snapshot replacement before streaming resumes;
- optional read-only account equity, collateral, positions, and pending orders;
- account selection and periodic account-state refresh;
- a keyboard-driven terminal UI.

Transaction construction, signing, submission, and private-key handling are deliberately outside
this read-only client.

## Run

```bash
cargo run --bin cinder
```

The default host is `https://v2-preview.aftermath.finance`. Override it when needed:

```bash
AFTERMATH_API_URL=https://v2-preview.aftermath.finance cargo run --bin cinder
```

Set an optional public Sui address to show its mainnet USDC perpetuals accounts:

```bash
AFTERMATH_WALLET_ADDRESS=0x1111111111111111111111111111111111111111111111111111111111111111 \
  cargo run --bin cinder
```

The address must contain `0x` followed by exactly 64 hexadecimal digits. Cinder doesn't read
wallet files, private keys, or signatures. Without this variable, market-only mode is unchanged.

Use `j`/`k` or the arrow keys to select a market. Press `a` to cycle accounts when the wallet owns
more than one mainnet USDC account. Press `q` to quit.

For Docker Compose, copy `.env.example` to `.env`, adjust the optional values, and run:

```bash
docker compose up --build
```

## Verification

```bash
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo build
docker build --pull=false -t aftermath-cinder:test .
```

## API sources

- Site: <https://v2-preview.aftermath.finance>
- Swagger: <https://v2-preview.aftermath.finance/docs>
- OpenAPI: <https://v2-preview.aftermath.finance/api/openapi/spec.json>
- Integration skills: <https://github.com/AftermathFinance/skills>

The native endpoint and stream shapes were last checked against the preview OpenAPI and live
read-only market feeds on 2026-08-10.
