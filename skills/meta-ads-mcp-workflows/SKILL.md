---
name: meta-ads-mcp-workflows
description: "Playbooks para o servidor MCP armavita-meta-ads-mcp (Meta Ads v27): diagnóstico de conta, campanha completa pausada com validate_only, anúncios de WhatsApp/Messenger/Instagram Direct e ligação, criativos avançados (post existente, mídia do IG, parceria, por posicionamento, multimídia), impulsionar post do IG, duplicar objetos, upload de mídia, relatórios, públicos, leads, catálogo e CAPI. Use junto com a skill meta-ads-mcp quando o usuário pedir uma dessas tarefas na Meta."
---

# meta-ads-mcp: playbooks

Regras de segurança, variáveis e erros estão na skill `meta-ads-mcp`; leia antes da primeira escrita. Em todo playbook: **leia o estado atual, mostre a mudança, espere o ok, crie PAUSADO, uma escrita por vez, reconcilie antes de repetir.** IDs nos exemplos são placeholders (`act_<ID>`, `<PAGE_ID>`); troque pelos valores lidos da conta.

Detalhes e exemplos de argumentos:

| Referência | Conteúdo |
| --- | --- |
| [`references/diagnostico-e-relatorios.md`](references/diagnostico-e-relatorios.md) | Diagnóstico de conta, tendências, insights, relatórios assíncronos e CSV |
| [`references/campanha-completa.md`](references/campanha-completa.md) | Campanha → conjunto (geo, dayparting) → criativo → anúncio, com `build_mutation_plan` |
| [`references/mensagem-e-ligacao.md`](references/mensagem-e-ligacao.md) | WhatsApp, Messenger, Instagram Direct e `CALL_NOW` |
| [`references/criativos-e-midia.md`](references/criativos-e-midia.md) | `existing_post`, `instagram_media`, `placement_customized`, `multi_media`, `partnership_ad_code`, `boost_instagram_post`, `duplicate_ad_object`, uploads |
| [`references/publicos-leads-catalogo-capi.md`](references/publicos-leads-catalogo-capi.md) | Públicos, formulários de lead, catálogo e Conversions API |

## 1. Diagnóstico de conta (só leitura)

1. `inspect_access_token` → `list_ad_accounts` → `read_ad_account`.
2. `read_opportunity_score` (com `include_history`/`include_reasons` se pedirem tendência) + `list_recommendations`.
3. `list_delivery_issues` (campanha, conjunto, anúncio com `issues_info`, reprovação ou `WITH_ISSUES`).
4. `read_performance_trend` na conta ou na campanha suspeita (janela atual vs anterior).
5. Ponte oficial, se ligada: `ads_get_errors` (entity_ids), `ads_insights_anomaly_signal`, `ads_insights_industry_benchmark`, `ads_insights_performance_vs_peers`, `ads_get_opportunity_score`.
6. Responda separando fato medido, hipótese e próximo passo. Nenhuma escrita neste fluxo.

## 2. Campanha completa pausada

1. Leia: `list_pages`, `read_ad_assets` (`page_instagram_accounts`), `list_ad_images`/`list_ad_videos`, `search_geo_locations`, `search_interests`.
2. Primeiro uso do formato na conta: `build_mutation_plan` (create `campaign`) → confira `provider_validated: true` → ok do usuário → `apply_mutation_plan`. Já conhecido: `create_campaign` (PAUSED).
3. Conjunto: `create_ad_set` com `geo_locations` (cidades com raio, regiões, CEP ou coordenadas) e, se pedirem horário, `adset_schedule` com orçamento `lifetime` + `end_time`. Valide antes com `build_mutation_plan` (create `ad_set`) quando for formato novo.
4. Criativo: `create_ad_creative` (ou plano `ad_creative` no primeiro uso) → `generate_creative_previews`.
5. Anúncio: `create_ad` (PAUSED) → `list_ad_previews` → mostrar ao usuário. Ativar com `update_campaign`/`update_ad_set`/`update_ad` `status: ACTIVE` só depois do ok.

## 3. Mensagem e ligação

- WhatsApp: conjunto `optimization_goal: CONVERSATIONS`, `destination_type: WHATSAPP`, `promoted_object: {kind: page}`; criativo `call_to_action.button: WHATSAPP_MESSAGE`, `link_url: https://api.whatsapp.com/send`. Essa combinação foi aceita pela Meta numa validação real com validate_only.
- Messenger: `MESSAGE_PAGE` + `destination_type: MESSENGER`. Instagram Direct: `INSTAGRAM_MESSAGE` + `INSTAGRAM_DIRECT`. Vários destinos: `MESSAGING_*`.
- Ligação: conjunto `optimization_goal: QUALITY_CALL`, `destination_type: PHONE_CALL`; criativo `CALL_NOW` com `phone_number` E.164 (aceito pela Meta em validação real).
- Vídeo com botão de mensagem não aceita `display_link`. Botões de mensagem e ligação não existem em `flexible_image` nem `catalog`.

## 4. Criativos avançados

- `existing_post`: `object_story_id` `<PAGE_ID>_<POST_ID>` (de `read_ad_assets` `page_posts`).
- `instagram_media`: `source_instagram_media_id` (de `read_ad_assets` `instagram_media`); `partnership` pede `page_id`.
- `partnership_ad_code`: `page_id` + `ad_code` + `partnership`. Em plano, o código só entra em `branded_content.instagram_boost_post_access_token` (topo, em `ad_creative`) ou `creative.branded_content.instagram_boost_post_access_token` (criativo inline em `ad`).
- `placement_customized`: 2 a 10 imagens ou vídeos, cada um com seus `placements`; no máximo um sem `placements`.
- `multi_media`: 2 a 10 mídias distintas; vídeo precisa de `thumbnail_url` e o criativo de `call_to_action`.
- Valide cada tipo com `build_mutation_plan` antes do primeiro uso real.

## 5. Impulsionar post do IG e duplicar

- `boost_instagram_post`: cria campanha, conjunto, criativo e anúncio, PAUSADOS. `status: ACTIVE` exige `apply_acknowledgement`. Não é atômico: em falha parcial, a resposta lista os IDs criados, o passo que falhou e os `not_attempted`; reconcilie no Gerenciador antes de repetir.
- `duplicate_ad_object`: 1 a 20 cópias de campanha, conjunto ou anúncio, exige `apply_acknowledgement`, cópias PAUSADAS. Para na primeira falha com `failed_index` e os IDs já criados; repetir cria mais cópias.

## 6. Mídia

- Imagem: `upload_ad_image_asset` com `local_file` (relativo a `META_MEDIA_ROOT`, JPEG/PNG até 15 MiB), `https_url` (pública, sem credenciais, sem redirecionar para http, IP privado bloqueado, 15 MiB, Content-Type e bytes conferidos) ou `existing_account_image` (copiar entre contas).
- Vídeo: `upload_ad_video_asset` com `local_file` (MP4/MOV até 512 MiB) ou `https_url` (a Meta baixa direto).
- Página/Instant Experience: `upload_page_ad_media`. Remoção: `delete_ad_media` com `removal_acknowledgement`.

## 7. Relatórios

- Pequeno: `list_insights` (`page_size` 25-50 em nível de anúncio).
- Grande: `create_insights_job` → `read_insights_job` até `Job Completed` → `export_insights_job` (CSV em `META_MEDIA_ROOT/reports/`) ou `read_insights_job_results` paginado.
- Tendência: `read_performance_trend`. Mudanças na conta: `list_recommendations`, `read_opportunity_score`.

## 8. Públicos, leads, catálogo, CAPI

- Públicos: `ensure_audience_set` (prévia → `plan_token` + `apply_acknowledgement`), `create_engagement_audience`, `create_lookalike_audience` (o conjunto que usar precisa de localização), `audit_audiences` antes de propor limpeza.
- Leads: `create_lead_form` (conteúdo não é editável depois), `read_lead_data`, `create_test_lead`/`delete_test_lead`, `set_lead_form_status` (arquivar pede `removal_acknowledgement`).
- Catálogo: `list_product_catalogs` → `list_products` → `upsert_product`/`batch_products`/`upload_catalog_feed` → `read_catalog_batch_status`; diagnóstico oficial `ads_catalog_get_dynamic_ads_health`.
- CAPI: `list_business_datasets` → `send_capi_events` com `test_event_code` primeiro → `read_dataset_quality`.
