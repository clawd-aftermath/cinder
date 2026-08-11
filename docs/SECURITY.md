# Security

Cinder is currently read-only. It doesn't load wallet keys, sign transactions, or submit
transactions. Report vulnerabilities privately to the repository maintainers.

The API base URL can be changed with `AFTERMATH_API_URL`. Treat a custom endpoint as trusted:
it controls all data rendered in the terminal.
