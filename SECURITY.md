# Security Policy

## Local Execution & Data Handling

Pivor runs entirely locally with zero telemetry and never uploads your code or configuration. Connected Agent CLIs may communicate with their respective external services according to their own authentication, network, and permission settings.

Pivor reads `PATH` and a small allowlist of non-sensitive proxy, certificate, and `*_HOME` environment variables from your local shell. These values are kept in memory only to locate and launch local CLIs; Pivor does not persist them to disk, write them to plaintext logs, or transmit them externally.

The background service binds exclusively to local loopback addresses and protects both the management API and HTTP MCP endpoint with a locally generated random bearer token.

## Reporting a Vulnerability

Please report security vulnerabilities privately through GitHub by navigating to **Security → Advisories → Report a vulnerability** in this repository. Include the affected version, reproduction steps, and potential impact. Do not disclose unpatched vulnerabilities in public issues or discussions.
