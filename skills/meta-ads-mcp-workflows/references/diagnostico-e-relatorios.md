# Diagnóstico de conta e relatórios

Tudo aqui é leitura, exceto `create_insights_job` (cria um job de relatório, não mexe em anúncios) e `export_insights_job` (grava um CSV local). Placeholders: `act_<ID>` é a conta, `<CAMPAIGN_ID>` uma campanha.

## 1. Conta e token

<!-- tool: inspect_access_token -->
```json
{}
```

<!-- tool: list_ad_accounts -->
```json
{"page_size": 25}
```

Se `inspect_access_token` mostrar escopos recomendados faltando, avise o usuário antes de seguir: sem eles, leads, comentários ou mídia de Página falham.

## 2. Opportunity score e recomendações

<!-- tool: read_opportunity_score -->
```json
{"ad_account_id": "act_<ID>", "include_history": true, "include_reasons": true}
```

- O score é da conta, nunca de uma campanha. O histórico atrasa até 2 dias; `to_date` precisa ser antes de hoje (padrão: dois dias atrás, UTC). Janela de no máximo 45 dias.
- As recomendações vêm de `list_recommendations`:

<!-- tool: list_recommendations -->
```json
{"ad_account_id": "act_<ID>", "page_size": 25}
```

## 3. Problemas de entrega

<!-- tool: list_delivery_issues -->
```json
{"ad_account_id": "act_<ID>", "levels": ["campaign", "adset", "ad"], "max_pages": 4, "max_results": 100}
```

Retorna só objetos com `issues_info`, motivo de reprovação (`ad_review_feedback`) ou status `DISAPPROVED`/`WITH_ISSUES`. Excluídos e arquivados são ignorados.

## 4. Tendência

<!-- tool: read_performance_trend -->
```json
{"object_id": "act_<ID>", "window_days": 7, "granularity": "daily", "metrics": ["spend", "impressions", "clicks", "ctr", "cpc", "cpm"], "action_types": ["lead", "onsite_conversion.messaging_conversation_started_7d"]}
```

Compara a janela atual (padrão: 7 dias terminando ontem, UTC) com a anterior de mesmo tamanho. Cada tipo em `action_types` vira `actions:<tipo>` e `cost_per_action:<tipo>`. Dias sem entrega contam como zero. `object_id` pode ser conta, campanha, conjunto ou anúncio; o resultado fica nesse nível.

## 5. Ponte oficial (se ligada)

<!-- tool: ads_get_errors -->
```json
{"entity_ids": ["<CAMPAIGN_ID>"], "limit": 50}
```

<!-- tool: ads_insights_anomaly_signal -->
```json
{"ad_account_id": "<ID>"}
```

<!-- tool: ads_insights_industry_benchmark -->
```json
{"ad_account_id": "<ID>"}
```

- As tools oficiais pedem o id da conta só com dígitos (sem `act_`).
- Deixe de fora `advertiser_request` (pede as palavras literais do usuário) e `after_answer_offer_report` (a própria descrição diz para não enviar).
- Outras úteis: `ads_insights_performance_vs_peers`, `ads_insights_auction_ranking_benchmarks`, `ads_insights_advertiser_context`, `ads_get_help_article` (`search_query`).
- Se responderem `OFFICIAL_MCP_UNAVAILABLE`, siga com as nativas dos passos 2 a 4.

## 6. Insights diretos

<!-- tool: list_insights -->
```json
{"object_id": "act_<ID>", "level": "campaign", "date_preset": "last_7d", "fields": ["campaign_name", "spend", "impressions", "clicks", "ctr", "cpc", "actions"], "page_size": 25}
```

Com filtro e período fixo:

<!-- tool: list_insights -->
```json
{"object_id": "act_<ID>", "level": "ad", "time_range": {"since": "2026-11-01", "until": "2026-11-30"}, "fields": ["ad_name", "spend", "actions", "cost_per_action_type"], "options": {"filtering": [{"field": "spend", "operator": "GREATER_THAN", "value": 0}]}, "page_size": 50}
```

- `reach` e outras métricas não aditivas não são somadas pelo servidor; peça o nível certo em vez de somar linhas.
- `breakdowns` (por exemplo `["age", "gender"]`) multiplicam as linhas: prefira relatório assíncrono.

## 7. Relatório grande (assíncrono + CSV)

1. Criar o job:

<!-- tool: create_insights_job -->
```json
{"object_id": "act_<ID>", "level": "ad", "date_preset": "last_30d", "time_increment": "1", "fields": ["date_start", "campaign_name", "adset_name", "ad_name", "spend", "impressions", "clicks", "actions"]}
```

2. Acompanhar até concluir:

<!-- tool: read_insights_job -->
```json
{"report_run_id": "<REPORT_RUN_ID>"}
```

3. Exportar para `META_MEDIA_ROOT/reports/` (devolve só caminho, linhas e colunas):

<!-- tool: export_insights_job -->
```json
{"report_run_id": "<REPORT_RUN_ID>", "file_name": "conta-30d-por-anuncio.csv", "max_rows": 20000}
```

Sem `META_MEDIA_ROOT`, use `read_insights_job_results` paginado (`page_size` até 200). `create_insights_job` repetido cria outro job; reaproveite o `report_run_id`.

## 8. Comentários e anúncios específicos

- `read_ad`, `read_ad_creative`, `inspect_ad_object` para o estado de um objeto; `batch_read` lê até 50 objetos numa chamada (só GET).
- `read_ad_comments` lê comentários do criativo atual; `manage_ad_comment` responde/oculta (escrita, pede aprovação).
