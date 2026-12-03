# Públicos, leads, catálogo e Conversions API

Grupos: `audiences`, `leads`, `catalogs`, `measurement`. Se a tool não aparece, ela está fora de `META_ADS_TOOLSETS`.

## 1. Públicos

### Saúde antes de mexer

<!-- tool: audit_audiences -->
```json
{"ad_account_id": "act_<ID>"}
```

Status da Meta: pequeno demais para entregar (delivery 300), ainda populando (operation 441, já pode usar), pequeno demais para semente de semelhante (menos de 100 pessoas), públicos com a mesma regra. Nunca apague sem `removal_acknowledgement: "CONFIRM_META_ADS_REMOVALS"` e ok do usuário.

### Conjunto de públicos sem duplicar (`ensure_audience_set`)

1. Prévia (sem `apply_acknowledgement`): lista o que cria, o que já existe e o que pula (ativo ausente ou evento de pixel que nunca disparou nos últimos 30 dias), e devolve `plan_token`.

<!-- tool: ensure_audience_set -->
```json
{"ad_account_id": "act_<ID>", "preset": "funnel_core", "instagram_account_id": "<IG_USER_ID>", "page_id": "<PAGE_ID>", "pixel_id": "<PIXEL_ID>", "label_language": "pt_br", "name_prefix": "[Cliente] "}
```

2. Mostre a prévia. Com o ok, repita a mesma entrada com `plan_token` e a frase:

<!-- tool: ensure_audience_set -->
```json
{"ad_account_id": "act_<ID>", "preset": "funnel_core", "instagram_account_id": "<IG_USER_ID>", "page_id": "<PAGE_ID>", "pixel_id": "<PIXEL_ID>", "label_language": "pt_br", "name_prefix": "[Cliente] ", "plan_token": "<PLAN_TOKEN>", "apply_acknowledgement": "APPLY_LIVE_META_ADS_CHANGES"}
```

- `PLAN_CHANGED`: a conta mudou; refaça a prévia.
- Presets: `funnel_core` (cerca de 12 públicos de funil) e `engagement_matrix` (todos os eventos por janela). Cada público leva `armavita:set=<set>;key=<key>` na descrição, então rodar de novo não duplica, mesmo após renomear. A tool nunca apaga.
- Retenção máxima: Instagram e Página 730 dias; site 180 dias; `purchase` 730 dias.
- O IG vem de `read_ad_assets` (`page_instagram_accounts`).

### Um público de engajamento

<!-- tool: create_engagement_audience -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "[Cliente] IG engajou 90d - exceto compradores",
  "inclusions": [
    {"source": "instagram", "instagram_account_id": "<IG_USER_ID>", "event": "engaged", "retention_days": 90},
    {"source": "facebook_page", "page_id": "<PAGE_ID>", "event": "engaged", "retention_days": 90}
  ],
  "exclusions": [
    {"source": "website", "pixel_id": "<PIXEL_ID>", "event": "purchase", "retention_days": 180}
  ]
}
```

Inclusões combinam em OU. Repetir cria outro público: confira `list_custom_audiences` antes.

### Semelhante

<!-- tool: create_lookalike_audience -->
```json
{"ad_account_id": "act_<ID>", "name": "[Cliente] LAL 1% compradores", "origin_audience_id": "<AUDIENCE_ID>", "lookalike_spec": {"ratio": 0.01, "audience_type": "similarity"}}
```

Na v27 o semelhante não tem país: entrega nos locais do conjunto que o usa, então o conjunto **precisa** de localização. Semente com menos de 100 pessoas não serve.

Outras: `create_custom_audience`, `manage_custom_audience_users` (listas com hash), `share_custom_audience`, `estimate_audience_size`, `query_targeting`, `search_behaviors`, `search_demographics`, `suggest_interests`.

## 2. Leads (formulários instantâneos)

Precisa de acesso de lead à Página. O conteúdo do formulário não pode ser editado depois: para mudar, crie outro e arquive o antigo.

<!-- tool: create_lead_form -->
```json
{
  "page_id": "<PAGE_ID>",
  "fields": {
    "name": "Avaliação gratuita - nov",
    "locale": "PT_BR",
    "questions": [{"type": "FULL_NAME"}, {"type": "PHONE"}, {"type": "EMAIL"}],
    "privacy_policy": {"url": "https://example.com/privacidade"},
    "is_optimized_for_quality": true
  }
}
```

- `fields` aceita `name`, `locale`, `questions` (1 a 25, cada uma com `type`), `privacy_policy.url` (https) e opcionais como `context_card`, `custom_disclaimer`, `thank_you_page`, `tracking_parameters`.
- Capa: `cover_photo_relative_path` (relativo a `META_MEDIA_ROOT`, exige `pages_manage_posts`). Arquivo entregue: `gated_file_relative_path` com `thank_you_page.button_type = VIEW_ON_FACEBOOK`.
- No criativo, ligue o formulário por `call_to_action.lead_form_id` (por exemplo botão `SIGN_UP`), com conjunto de geração de leads.

Ler formulários e leads:

<!-- tool: read_lead_data -->
```json
{"target": {"kind": "forms", "page_id": "<PAGE_ID>"}}
```

<!-- tool: read_lead_data -->
```json
{"target": {"kind": "leads", "object_id": "<FORM_ID>", "source": "form"}, "options": {"fields": ["id", "created_time", "field_data"], "page_size": 25}}
```

Respostas só vêm com `field_data` pedido (ou lendo um lead por `kind: lead`). São dados pessoais: mostre só o necessário e não grave em memória ou notas.

Teste (um lead de teste por formulário; apague o anterior com `delete_test_lead` antes):

<!-- tool: create_test_lead -->
```json
{"form_id": "<FORM_ID>", "field_data": [{"name": "full_name", "values": ["Teste Exemplo"]}, {"name": "email", "values": ["teste@example.com"]}]}
```

Arquivar (pede a frase de remoção):

<!-- tool: set_lead_form_status -->
```json
{"page_id": "<PAGE_ID>", "form_id": "<FORM_ID>", "status": "ARCHIVED", "removal_acknowledgement": "CONFIRM_META_ADS_REMOVALS"}
```

Webhooks: `manage_lead_subscription` (precisa de um callback já existente no app; o servidor não hospeda webhook).

## 3. Catálogo

<!-- tool: list_product_catalogs -->
```json
{"business_id": "<BUSINESS_ID>"}
```

<!-- tool: list_products -->
```json
{"product_catalog_id": "<CATALOG_ID>", "page_size": 25}
```

Um produto (preço em centavos, `price_minor_units`):

<!-- tool: upsert_product -->
```json
{
  "product_catalog_id": "<CATALOG_ID>",
  "product": {
    "retailer_id": "SKU-001",
    "name": "Kit clareamento",
    "description": "Kit para uso em casa com moldeira.",
    "availability": "in_stock",
    "condition": "new",
    "price_minor_units": 19990,
    "currency": "BRL",
    "url": "https://example.com/produtos/sku-001",
    "image_url": "https://example.com/img/sku-001.jpg",
    "brand": "Marca Exemplo"
  }
}
```

Em lote (até 100 operações; aqui o preço é decimal em `price_amount`):

<!-- tool: batch_products -->
```json
{
  "product_catalog_id": "<CATALOG_ID>",
  "operations": [
    {"operation": "upsert", "retailer_id": "SKU-001", "product": {"availability": "out_of_stock"}},
    {"operation": "upsert", "retailer_id": "SKU-002", "product": {"title": "Escova elétrica", "price_amount": "249.90", "currency": "BRL", "availability": "in_stock", "condition": "new", "url": "https://example.com/produtos/sku-002", "image_url": "https://example.com/img/sku-002.jpg"}}
  ]
}
```

- Operação `delete` exige `removal_acknowledgement`. Acompanhe o lote com `read_catalog_batch_status` (`catalog_id`, `handle`, `kind: items`).
- Feed: `list_catalog_resources` (`collection: feeds`, `parent_id: <CATALOG_ID>`) → `upload_catalog_feed` (`kind: feed`, `parent_id` = ID do feed, `url` https ou `local_path`). Padrão `update_only: true`; substituição total exige `removal_acknowledgement`.
- Diagnóstico: `create_feed_error_report`, `list_catalog_resources` (`diagnostics`, `upload_errors`) e, pela ponte oficial, `ads_catalog_get_dynamic_ads_health` (`catalog_id` ou `product_set_id`).

## 4. Conversions API

<!-- tool: list_business_datasets -->
```json
{"business_id": "<BUSINESS_ID>"}
```

Teste primeiro com o código de Eventos de Teste do Gerenciador de Eventos; tire `test_event_code` só para produção. E-mail, telefone e nome são normalizados e passam por SHA-256 no servidor antes de sair.

<!-- tool: send_capi_events -->
```json
{
  "dataset_id": "<PIXEL_ID>",
  "test_event_code": "TEST12345",
  "events": [
    {
      "event_name": "Lead",
      "event_time": 1796137200,
      "action_source": "website",
      "event_source_url": "https://example.com/obrigado",
      "event_id": "lead-0001",
      "user_data": {"emails": ["cliente@example.com"], "phones": ["+5511999999999"], "client_user_agent": "Mozilla/5.0"},
      "custom_data": {"value": 0, "currency": "BRL"}
    }
  ]
}
```

- `event_time` é o Unix em segundos do momento real do evento (o do exemplo é fixo); eventos com mais de 7 dias são recusados. Use o mesmo `event_id` do evento do navegador para deduplicar.
- `website` exige `event_source_url` https. Até 50 eventos por chamada.
- Qualidade: `read_dataset_quality` (`business_id`, `dataset_id`). Pixel pela ponte oficial: `ads_pixel_event_read`, `ads_pixel_parameter_read`.
- Conversões personalizadas: `list_custom_conversions`, `create_custom_conversion`, `update_custom_conversion`, `delete_custom_conversion` (remoção pede a frase).
