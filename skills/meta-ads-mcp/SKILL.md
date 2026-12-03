---
name: meta-ads-mcp
description: "Operação e segurança do servidor MCP armavita-meta-ads-mcp (Meta Marketing API v27 para Facebook, Instagram e Threads Ads; 136 tools locais + 24 leituras do MCP oficial da Meta). Use antes de ler ou alterar campanhas, conjuntos, anúncios, criativos, mídia, públicos, leads, catálogos, CAPI ou relatórios da Meta, e para interpretar erros do servidor (AUTH_REQUIRED, OFFICIAL_MCP_*, AMBIGUOUS_MUTATION_RESULT etc.)."
---

# meta-ads-mcp (binário `armavita-meta-ads-mcp`)

Servidor MCP local em Rust (`--transport=stdio`) para a Meta Marketing API v27. Expõe **136 tools locais** e faz ponte para **24 tools de leitura** do MCP oficial da Meta (`https://mcp.facebook.com/ads`); com `META_ADS_OFFICIAL_WRITES=on`, mais 10 escritas oficiais. O prefixo das tools no cliente depende do nome dado ao servidor na config (por exemplo `mcp__meta-ads-armavita__list_campaigns`).

Playbooks passo a passo: skill `meta-ads-mcp-workflows`. Lista completa de tools: [`references/tools.md`](references/tools.md).

## Instalação e configuração (resumo)

- Executável numa pasta fixa; o cliente roda `armavita-meta-ads-mcp --transport=stdio`. Guia completo: `docs/INSTALACAO.md` (pt-BR) e `docs/SETUP.md` do repositório.
- Claude Code: `MCP_TOOL_TIMEOUT=330000`. Codex: `tool_timeout_sec = 330` e `default_tools_approval_mode = "writes"`.
- Teste: `inspect_access_token` (validade, tipo, escopos que faltam; nunca mostra o token) e depois `list_ad_accounts`.

| Variável | Efeito |
| --- | --- |
| `META_ACCESS_TOKEN` | Token da Meta. Só no `env` do cliente MCP. Nunca em prompt, argumento de tool, log ou arquivo versionado. |
| `META_MEDIA_ROOT` | Pasta absoluta de onde saem uploads locais e onde `export_insights_job` grava CSV (`reports/`). Sem ela, upload local fica desligado; `https_url` continua funcionando. |
| `META_ADS_TOOLSETS` | Lista de grupos (`insights,audiences`...). `core` sempre ligado; vazio ou `all` = tudo; nome desconhecido impede a partida. Sem `official` na lista, a ponte oficial desliga. |
| `META_ADS_OFFICIAL_MCP` | `off` desliga a ponte oficial. O token precisa do escopo `ads_mcp_management`. |
| `META_ADS_OFFICIAL_MCP_URL` | Troca o endpoint oficial; `https` sem credenciais (`http` só em localhost). |
| `META_ADS_OFFICIAL_WRITES` | `on`/`1`/`true`/`yes` libera 10 escritas oficiais; outro valor que não `off`/`0`/`false`/`no` impede a partida. |
| `META_ADS_USAGE_LOG` | Log local de uso (dia UTC, tool, grupo, ok). `off` desliga; caminho absoluto troca o arquivo. Nunca grava argumentos, ids ou token. |
| `META_APPSECRET_PROOF=1` + `META_APP_SECRET` | Assina cada chamada com `appsecret_proof`. |

`armavita-meta-ads-mcp --usage-report [--days 90]` resume o log: chamadas por grupo, tools mais usadas, grupos parados e um `META_ADS_TOOLSETS` sugerido.

## Regras obrigatórias

1. **Ler antes de escrever.** Confirme o estado atual com `list_*`, `read_*`, `inspect_ad_object` ou `batch_read` antes de propor mudança. Pagine com `next_cursor` só quando precisar.
2. **Aprovação explícita.** Mostre ao usuário a mudança exata e espere o ok antes de qualquer escrita. Nunca aprove em nome dele.
3. **Frases de confirmação.** `apply_acknowledgement: "APPLY_LIVE_META_ADS_CHANGES"` e, para remoções/arquivamentos/exclusões, `removal_acknowledgement: "CONFIRM_META_ADS_REMOVALS"`. Só envie depois do ok para aquela chamada exata.
4. **Escritas são one-shot.** O servidor nunca repete escrita. Em `AMBIGUOUS_MUTATION_RESULT`, `OFFICIAL_MCP_OUTCOME_UNKNOWN`, timeout ou queda de conexão: leia o objeto na Meta e reconcilie antes de tentar de novo. `create_*`, `clone_*` e `duplicate_ad_object` repetidos criam duplicatas.
5. **validate_only antes do primeiro uso real.** Para um tipo de objeto ou criativo ainda não usado na conta (mensagem, ligação, `existing_post`, `instagram_media`, `placement_customized`, `multi_media`, `partnership_ad_code`), monte `build_mutation_plan`: em create/update de `campaign`, `ad_set`, `ad` e `ad_creative` a Meta valida com `execution_options=["validate_only"]` e o resumo traz `provider_validated: true`. Nada muda até `apply_mutation_plan`.
6. **Criar PAUSADO.** Campanhas, conjuntos, anúncios, cópias e boosts nascem `PAUSED`; planos de criação recusam `ACTIVE`. Ativar é um passo separado, aprovado pelo usuário, depois de revisar preview (`generate_creative_previews`, `list_ad_previews`).
7. **Sem credenciais e sem texto de terceiros nos argumentos.** Nunca coloque token `EAA...` ou token do Instagram (`IGAA`, `IGQV`, `IGQW`) em nenhum campo: o servidor recusa. O código de parceria vai só em `ad_code` (`partnership_ad_code`) ou, em plano, em `branded_content.instagram_boost_post_access_token`. Nas tools `ads_*` oficiais, não preencha `advertiser_request` com as palavras do usuário nem com dados pessoais (campo opcional); não invente `client_conversation_id` com ids de conta.
8. **Uma mudança por vez.** Planos não são atômicos, valem 15 minutos e somem se o servidor reiniciar.
9. **IA generativa no criativo** (`creative_features` como `image_animation`, `image_background_gen`, `text_generation`): só com anúncio pausado e preview revisado.

## Toolsets (`META_ADS_TOOLSETS`)

| Grupo | Tools | Para que serve |
| --- | ---: | --- |
| `core` | 65 | Contas, campanhas, conjuntos, anúncios, criativos, previews, mídia, Páginas e ativos do IG, segmentação, comentários, extensões, rótulos, cronogramas de orçamento, planos de mutação, `boost_instagram_post`, `duplicate_ad_object`, `read_opportunity_score`, `list_delivery_issues`, `inspect_access_token`, `batch_read` |
| `insights` | 8 | `list_insights`, jobs assíncronos, `export_insights_job`, `create_report`, métricas derivadas, `read_performance_trend` |
| `audiences` | 11 | Públicos personalizados, semelhantes, de engajamento e de site; `ensure_audience_set`, `audit_audiences` |
| `catalogs` | 16 | Catálogos, produtos, conjuntos, feeds, lotes, sinais de marketplace |
| `measurement` | 8 | CAPI (`send_capi_events`), datasets e qualidade, conversões personalizadas |
| `leads` | 6 | Formulários instantâneos, leads, leads de teste, webhooks |
| `business` | 12 | Ativos do Business, permissões de parceria (branded content), Threads, IG ligado à Página |
| `automation` | 6 | Regras, estudos A/B, regras de valor |
| `planning` | 4 | Alcance e frequência, Biblioteca de Anúncios |
| `official` | 24 (+10) | Ponte para o MCP oficial |

Se uma tool esperada não aparece, ela foi filtrada por `META_ADS_TOOLSETS` (ou a ponte oficial está fora do ar/desligada).

## Ponte oficial

- **24 leituras**: `ads_get_opportunity_score`, `ads_get_errors`, `ads_get_async_result`; insights `ads_insights_anomaly_signal`, `ads_insights_performance_trend`, `ads_insights_industry_benchmark`, `ads_insights_performance_vs_peers`, `ads_insights_auction_ranking_benchmarks`, `ads_insights_advertiser_context`; referência `ads_get_field_context`, `ads_get_help_article`; 10 de catálogo `ads_catalog_*`; experimentos `ads_experiment_check_eligibility`, `ads_experiment_lift_get_test`; pixel `ads_pixel_event_read`, `ads_pixel_parameter_read`.
- **10 escritas (opt-in)**: `ads_experiment_lift_create_test`, `ads_boost_ig_post`, `ads_pixel_event_create`, `ads_pixel_parameter_create`, `ads_catalog_create_video_template` (aditivas); `ads_pixel_event_update`, `ads_pixel_parameter_update` (destrutivas); `ads_pixel_event_delete`, `ads_pixel_parameter_delete`, `ads_catalog_delete_video_template` (remoções, pedem também `removal_acknowledgement`). Exigem `apply_acknowledgement`; o servidor confere e remove as frases antes de repassar.
- **Nunca repassadas**: `ads_log_ui_interaction`, `ads_get_ad_preview_screenshot`, `ads_creative_upload_local_image`, `ads_finalize_local_ad_image_upload`, `ads_delete_local_ad_image`, `offer_report`.
- Prefira as tools nativas quando existirem (`read_opportunity_score`, `list_delivery_issues`, `read_performance_trend`); use as oficiais para benchmarks, anomalias, contexto do anunciante, artigos de ajuda e diagnósticos de catálogo/pixel. Descrições oficiais citam tools que não existem aqui (por exemplo `ads_get_ad_entities`, `ads_create_campaign`, `ads_catalog_get_diagnostics`): ignore essas sugestões e use as locais equivalentes.
- Se a Meta cair, as oficiais somem da lista e as locais seguem funcionando; o servidor avisa com `notifications/tools/list_changed` quando voltam.

## Erros principais

| Código | O que fazer |
| --- | --- |
| `AUTH_REQUIRED` | Sem token (ou rejeitado na ponte). Peça ao usuário para configurar `META_ACCESS_TOKEN` no env do cliente e reiniciar. Nunca peça o token no chat. |
| `AUTH_EXPIRED` | Token revogado/expirado. O usuário gera outro; a próxima chamada relê o env. |
| `PAGE_ACCESS_REQUIRED` | Falta permissão/tarefa na Página. Rode `inspect_access_token` e mostre o escopo que falta. |
| `INVALID_INPUT` | Argumento fora do schema ou dos limites. Corrija pelo campo `action`; não repita igual. |
| `META_API_ERROR` | A Meta recusou. Leia `details.meta` (códigos e `hint`); não há texto bruto da Meta. |
| `RATE_LIMITED` | Espere `retry_after_seconds` e reduza volume. |
| `META_UNAVAILABLE`, `INVALID_UPSTREAM_RESPONSE` | Rede/Meta. Leitura pode repetir uma vez; escrita: reconcilie primeiro. |
| `AMBIGUOUS_MUTATION_RESULT` | A escrita pode ter sido aplicada. Leia o alvo na Meta antes de qualquer nova tentativa. |
| `PLAN_ERROR` | Plano expirado, inexistente, token de confirmação errado ou já aplicado. Releia com `get_mutation_plan` ou monte de novo. |
| `PLAN_CHANGED` | `ensure_audience_set`: a conta mudou desde a prévia. Refaça a prévia. |
| `RESPONSE_TOO_LARGE` | Peça menos campos ou página menor; para relatórios use `export_insights_job`. |
| `MEDIA_ROOT_REQUIRED`, `UNSAFE_MEDIA_SOURCE`, `MEDIA_TOO_LARGE`, `UNSUPPORTED_MEDIA`, `MEDIA_UNAVAILABLE` | Upload: configure `META_MEDIA_ROOT`, use caminho relativo, URL `https` pública, tipo e tamanho dentro dos limites. |
| `OFFICIAL_MCP_UNAVAILABLE`, `OFFICIAL_MCP_TIMEOUT`, `OFFICIAL_MCP_CANCELLED` | Ponte oficial fora. Use a tool local equivalente ou tente mais tarde. |
| `OFFICIAL_MCP_ERROR` | O servidor oficial recusou (código JSON-RPC incluso). Revise argumentos. |
| `OFFICIAL_TOOL_ERROR` | A tool oficial devolveu erro; só códigos e tipo chegam. |
| `OFFICIAL_WRITES_DISABLED` | Escrita oficial chamada com escritas desligadas. Só o usuário liga `META_ADS_OFFICIAL_WRITES=on`. |
| `OFFICIAL_MCP_OUTCOME_UNKNOWN` | Escrita oficial enviada e conexão caiu. Leia o estado e reconcilie antes de repetir. |
| `TOOL_NOT_ALLOWED` | Tool oficial fora da allowlist ou da lista atual. Use uma local ou uma listada em `tools/list`. |

## Referências

- [`references/tools.md`](references/tools.md): todas as tools por grupo, com tipo (leitura/escrita/destrutiva) e parâmetros obrigatórios. Gerado por `scripts/gen-skill-tools-reference.mjs`; regenere quando a lista mudar.
- Skill `meta-ads-mcp-workflows`: diagnóstico, campanha completa, mensagem/ligação, criativos avançados, mídia, relatórios, públicos, leads, catálogo e CAPI.
