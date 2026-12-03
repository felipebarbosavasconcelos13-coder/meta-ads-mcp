# Campanha completa pausada

Fluxo: campanha → conjunto → criativo → anúncio, tudo `PAUSED`, com validação da Meta (`validate_only`) antes do primeiro uso de cada formato. Exemplo: campanha de tráfego para site. Valores de orçamento são em centavos da moeda da conta (`5000` = R$ 50,00).

## 0. Ler antes

<!-- tool: list_pages -->
```json
{"page_size": 25}
```

<!-- tool: read_ad_assets -->
```json
{"target": {"kind": "page_instagram_accounts", "page_id": "<PAGE_ID>"}}
```

<!-- tool: search_geo_locations -->
```json
{"query": "Campinas", "location_types": ["city"], "page_size": 5}
```

<!-- tool: search_interests -->
```json
{"query": "Odontologia", "page_size": 10}
```

Confira também `list_campaigns` (para não duplicar nome) e `list_ad_images` (hash de imagens já enviadas).

## 1. Validar com `build_mutation_plan` (primeiro uso)

`build_mutation_plan` congela **uma** requisição Graph. Em create/update de `campaign`, `ad_set`, `ad` e `ad_creative` a Meta valida com `validate_only` e o resumo vem com `provider_validated: true`. Os `fields` são campos Graph crus (não os campos tipados das tools `create_*`). Credenciais, `execution_options` e campos de conta do WhatsApp Business são recusados; criar com `status: ACTIVE` também.

<!-- tool: build_mutation_plan -->
```json
{
  "reason": "Campanha de tráfego nova, pausada",
  "action": {
    "type": "create",
    "resource_type": "campaign",
    "ad_account_id": "act_<ID>",
    "fields": {
      "name": "[Cliente] Tráfego - Site",
      "objective": "OUTCOME_TRAFFIC",
      "status": "PAUSED",
      "special_ad_categories": [],
      "is_adset_budget_sharing_enabled": false
    }
  }
}
```

- Erro aqui = a Meta recusaria de verdade. Corrija e monte de novo (`discard_mutation_plan` no anterior).
- Mostre ao usuário o `plan` (preview, `field_names`, `provider_validated`). Com o ok:

<!-- tool: apply_mutation_plan -->
```json
{"plan_id": "<PLAN_ID>", "confirmation_token": "<CONFIRMATION_TOKEN>", "apply_acknowledgement": "APPLY_LIVE_META_ADS_CHANGES"}
```

- O plano vale 15 minutos e cada `apply` envia a requisição uma vez. Em `AMBIGUOUS_MUTATION_RESULT`, leia a conta (`list_campaigns`) antes de montar outro.
- O objeto filho só valida com o pai existente: crie a campanha (pausada) antes de validar o conjunto, e o conjunto antes do anúncio.

## 2. Campanha (tool tipada)

Quando o formato já foi validado na conta:

<!-- tool: create_campaign -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "[Cliente] Tráfego - Site",
  "objective": "OUTCOME_TRAFFIC",
  "budget": {"kind": "ad_set_level", "share_across_ad_sets": false},
  "special_ad_categories": [],
  "status": "PAUSED"
}
```

Orçamento na campanha (CBO): `"budget": {"kind": "daily", "amount": 5000}` e, nos conjuntos, `"budget": {"kind": "campaign"}`.

## 3. Conjunto com cidade e raio

<!-- tool: create_ad_set -->
```json
{
  "ad_account_id": "act_<ID>",
  "campaign_id": "<CAMPAIGN_ID>",
  "name": "Campinas 17 km - 25-55",
  "optimization_goal": "LANDING_PAGE_VIEWS",
  "billing_event": "IMPRESSIONS",
  "destination_type": "WEBSITE",
  "budget": {"kind": "daily", "amount": 5000},
  "bid": {"strategy": "LOWEST_COST_WITHOUT_CAP"},
  "targeting": {
    "geo_locations": {"cities": [{"key": "<CITY_KEY>", "radius": 17, "distance_unit": "kilometer"}]},
    "age_min": 25,
    "age_max": 55,
    "interests": [{"id": "<INTEREST_ID>"}],
    "targeting_automation": {"advantage_audience": false}
  },
  "status": "PAUSED"
}
```

Regras de localização (`geo_locations`, pelo menos uma): `countries` (até 250), `regions` (`{key}`), `cities` (`{key, radius, distance_unit}`; raio 10-50 milhas ou 17-80 km, sempre com a unidade), `zips` (`{key}` no formato `CC:código` devolvido por `search_geo_locations`, como `US:94304`), `custom_locations` (`{latitude, longitude, radius, distance_unit}`; 0,63-50 milhas ou 1-80 km). A Meta recusa locais sobrepostos (país + região dele). Raio em vários locais pode falhar (subcódigo 1815946): um conjunto por local resolve.

Antes de criar, `estimate_audience_size` com o mesmo `targeting` mostra se o público é entregável.

## 4. Conjunto com horário (dayparting)

`adset_schedule` exige orçamento `lifetime` com `end_time` (o servidor recusa diário e envia `pacing_type=["day_parting"]`). Minutos em horas cheias (0 a 1440), `days` de 0 (domingo) a 6 (sábado), sem sobreposição no mesmo dia.

<!-- tool: create_ad_set -->
```json
{
  "ad_account_id": "act_<ID>",
  "campaign_id": "<CAMPAIGN_ID>",
  "name": "Campinas - horário comercial",
  "optimization_goal": "LANDING_PAGE_VIEWS",
  "billing_event": "IMPRESSIONS",
  "destination_type": "WEBSITE",
  "budget": {"kind": "lifetime", "amount": 150000},
  "start_time": 1796137200,
  "end_time": 1798729200,
  "adset_schedule": [
    {"start_minute": 480, "end_minute": 1080, "days": [1, 2, 3, 4, 5], "timezone_type": "USER"},
    {"start_minute": 540, "end_minute": 780, "days": [6]}
  ],
  "targeting": {"geo_locations": {"regions": [{"key": "<REGION_KEY>"}]}, "age_min": 25},
  "status": "PAUSED"
}
```

Para desligar o horário depois: `update_ad_set` com `"adset_schedule": []`.

Validação crua equivalente do conjunto (primeiro uso):

<!-- tool: build_mutation_plan -->
```json
{
  "reason": "Conjunto de tráfego, validar antes de criar",
  "action": {
    "type": "create",
    "resource_type": "ad_set",
    "ad_account_id": "act_<ID>",
    "fields": {
      "name": "Campinas 17 km - 25-55",
      "campaign_id": "<CAMPAIGN_ID>",
      "optimization_goal": "LANDING_PAGE_VIEWS",
      "billing_event": "IMPRESSIONS",
      "destination_type": "WEBSITE",
      "daily_budget": 5000,
      "bid_strategy": "LOWEST_COST_WITHOUT_CAP",
      "targeting": {"geo_locations": {"countries": ["BR"]}, "age_min": 25, "age_max": 55, "targeting_automation": {"advantage_audience": 0}},
      "status": "PAUSED"
    }
  }
}
```

## 5. Criativo de imagem

Imagem já enviada (hash de `list_ad_images` ou de `upload_ad_image_asset`):

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Imagem oferta - nov",
  "content": {
    "kind": "image",
    "page_id": "<PAGE_ID>",
    "instagram_user_id": "<IG_USER_ID>",
    "image": {"kind": "hash", "hash": "<IMAGE_HASH>"},
    "link_url": "https://example.com/oferta",
    "display_link": "example.com/oferta",
    "primary_text": "Agende sua avaliação esta semana.",
    "headline": "Avaliação gratuita",
    "call_to_action": {"button": "LEARN_MORE"}
  },
  "url_tags": "utm_source=meta&utm_medium=paid"
}
```

Várias opções de texto num anúncio só (2 a 5 cada): troque `primary_text`/`headline` por `primary_text_options`/`headline_options`/`description_options`. Não misture o campo único e a lista do mesmo tipo.

Vídeo: `"kind": "video"`, `video_id`, `call_to_action` obrigatório e exatamente um de `thumbnail_url` (https) ou `thumbnail_image_hash`.

Preview antes do anúncio:

<!-- tool: generate_creative_previews -->
```json
{"ad_account_id": "act_<ID>", "ad_format": "instagram_standard", "creative": {"id": "<CREATIVE_ID>"}}
```

## 6. Anúncio e ativação

<!-- tool: create_ad -->
```json
{"ad_account_id": "act_<ID>", "name": "Oferta nov - imagem 1", "ad_set_id": "<AD_SET_ID>", "ad_creative_id": "<CREATIVE_ID>", "status": "PAUSED"}
```

<!-- tool: list_ad_previews -->
```json
{"ad_id": "<AD_ID>", "ad_format": "mobile_feed_standard"}
```

Mostre o preview. Só com o ok explícito do usuário, ative de baixo para cima (anúncio, conjunto, campanha):

<!-- tool: update_ad -->
```json
{"ad_account_id": "act_<ID>", "ad_id": "<AD_ID>", "status": "ACTIVE"}
```

Depois, `update_ad_set` (`ad_set_id`) e `update_campaign` (`campaign_id`) com `"status": "ACTIVE"`. `ARCHIVED` é praticamente permanente: não use para "pausar".
