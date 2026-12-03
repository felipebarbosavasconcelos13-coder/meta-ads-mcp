# ArmaVita Meta Ads MCP

> **Fork build:** ready-to-run binaries for Windows, Linux and macOS are on this fork's
> [Releases](https://github.com/felipebarbosavasconcelos13-coder/armavita-meta-ads-mcp/releases);
> the installation guide in Portuguese is [docs/INSTALACAO.md](docs/INSTALACAO.md).

Manage Facebook, Instagram, and Threads ads from Claude Code, Codex, or another MCP-compatible assistant.

We built this for fast startup, low memory use, and broad advertising coverage in one local server.
**136 tools** cover campaigns, reporting, lead forms, catalogs, audiences, and more, with compact
responses and safeguards for sensitive changes. Related actions share tools to keep the list manageable.

It runs as a single executable with no Python environment to maintain and uses Meta Marketing API v27.

**Rust 2.0 release candidate:** smoke tested and heavily used internally.
Please [report any issues](https://github.com/EfrainTorres/armavita-meta-ads-mcp/issues) you run into.

## What you can do

| Area | Capabilities |
| --- | --- |
| Ads | Campaigns, ad sets, creatives, one-step Instagram post boosting, previews, budgets, schedules, delivery issues, and opportunity score |
| Reporting | Insights, filters, attribution settings, breakdowns, async reports, performance trends, and change history |
| Leads | Create and archive Instant Forms, retrieve submissions, test leads, and manage webhook subscriptions |
| Audiences | Custom, engagement, website and lookalike audiences, idempotent audience sets, audience health audit, saved-audience lookup, targeting, uploads, and sharing |
| Automation | Rules, A/B studies, value rules, and recommendations |
| Catalogs | Products, sets, feeds, batch updates, diagnostics, and catalog advertising settings |
| Creative assets | Account and Page media, playables, labels, and Instant Experiences |
| Engagement | Facebook/Instagram ad comments and supported Threads ad replies |
| Measurement and access | Pixels, datasets, CAPI, custom conversions, business assets, permissions, and publisher block lists |

Meta permissions and account eligibility still apply. [Setup and limitations](docs/SETUP.md).

It also bridges **24 read-only tools** from Meta's official Ads MCP (`https://mcp.facebook.com/ads`)
that have no native equivalent: opportunity score, benchmarks, anomalies, advertiser context,
help articles, catalog and pixel diagnostics, and lift-test reads. They use the same
`META_ACCESS_TOKEN` (it needs the `ads_mcp_management` scope); set `META_ADS_OFFICIAL_MCP=off` to
turn the bridge off. `META_ADS_OFFICIAL_WRITES=on` also bridges 10 official write tools (lift
tests, Instagram boosts, pixel events and parameters, catalog video templates); they need the same
explicit acknowledgements as local writes and are never retried.
[Official MCP bridge](docs/SETUP.md#official-meta-mcp-bridge).

## Why we rebuilt it in Rust

We rebuilt our [Python server](https://github.com/EfrainTorres/armavita-meta-ads-mcp/tree/python-legacy) for faster
startup, lower memory use, and a single executable with no Python environment to maintain.

| Metric | Python | Rust | Improvement |
| --- | ---: | ---: | ---: |
| Startup | 512 ms | 8.17 ms | **~63× faster** |
| Idle memory | 77.84 MiB | 16.30 MiB | **~79% less** |
| Runtime disk space | 45.7 MiB | 7.97 MiB | **~83% smaller** |

Original rewrite baseline, measured on macOS arm64 on August 20, 2026. Startup uses warm-run medians; loading tool definitions
was slower in this benchmark. [Full results and methodology](docs/BENCHMARKS.md).

The rebuild also keeps credentials out of tool calls and adds write plans you can review before
applying. [See what changed from Python](docs/MIGRATION.md).

## Get started

### 1. Install

Source builds require Rust 1.98.0, a C/C++ compiler, and CMake. From a checkout of the `rust` branch
or an extracted [source release](https://github.com/EfrainTorres/armavita-meta-ads-mcp/releases/tag/v2.0.0-rc.2):

```bash
cargo install --locked --path .
```

### 2. Authenticate

Set `META_ACCESS_TOKEN` in the environment used to launch your MCP client. Your token needs the
appropriate Meta permissions and access to the ad accounts you want to manage.

For browser login instead, set `META_APP_ID` and `META_APP_SECRET`, then run:

```bash
armavita-meta-ads-mcp --login
```

Browser login saves a private local token cache on macOS/Linux. On Windows, use `META_ACCESS_TOKEN`.
Never put credentials in prompts or committed configuration files.

### 3. Connect your assistant

For clients that use JSON MCP configuration, add:

```json
{
  "mcpServers": {
    "meta-ads-armavita": {
      "command": "armavita-meta-ads-mcp",
      "args": ["--transport=stdio"]
    }
  }
}
```

Claude Code can use the included [`.mcp.json`](.mcp.json). For Codex, use the
[TOML configuration example](docs/SETUP.md#client-configuration).

[Full setup guide](docs/SETUP.md): permissions, authentication, client settings, and media uploads.

## Agent skills

The [`skills/`](skills) folder has two agent skills (a folder with `SKILL.md` plus `references/`) that
teach an assistant how to run this server safely:

- [`skills/meta-ads-mcp`](skills/meta-ads-mcp/SKILL.md): configuration, mandatory safety rules,
  toolsets, the official bridge, error codes, and a generated reference of every tool
  ([`references/tools.md`](skills/meta-ads-mcp/references/tools.md)).
- [`skills/meta-ads-mcp-workflows`](skills/meta-ads-mcp-workflows/SKILL.md): playbooks with
  schema-valid argument examples (account diagnosis, paused campaign builds with `validate_only`,
  messaging and call ads, advanced creatives, boosting, duplication, media, reports, audiences,
  leads, catalogs, CAPI).

The skills are written in Brazilian Portuguese. To install, copy or link both folders into your
agent's skills directory: `~/.claude/skills/` (Claude Code), `~/.gemini/antigravity/skills/`
(Antigravity), `~/.codex/skills/` (Codex), or Hermes's skills folder. For example:

```sh
cp -r skills/meta-ads-mcp skills/meta-ads-mcp-workflows ~/.claude/skills/
```

After the tool list changes, regenerate the tool reference from a `tools/list` dump:

```sh
node scripts/gen-skill-tools-reference.mjs path/to/tools.json
```

## Before changing live ads

Keep write approvals enabled in your MCP client. Review mutation plans before applying them;
deletes require an explicit acknowledgement. The server never automatically retries a write.

Local file uploads are off by default. Set `META_MEDIA_ROOT` to a folder you control to enable
them; public HTTPS URL uploads for ad images and videos work without `META_MEDIA_ROOT`.
See [setup](docs/SETUP.md#media-uploads) and [security guidance](SECURITY.md) for details.

Coming from the Python version? Some tool names, inputs, and results have changed.
Read the [migration guide](docs/MIGRATION.md) before switching.

## License

Copyright (c) ArmaVita LLC. [GNU AGPLv3 only](LICENSE) (`AGPL-3.0-only`). Distributed without warranty.
