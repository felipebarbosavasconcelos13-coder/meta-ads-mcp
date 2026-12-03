# Anúncios de mensagem (WhatsApp, Messenger, Instagram Direct) e de ligação

O destino do **conjunto** e o botão do **criativo** precisam combinar. Valide com `build_mutation_plan` antes do primeiro uso real na conta e crie tudo `PAUSED`. Fluxo geral da campanha em [`campanha-completa.md`](campanha-completa.md).

| Destino | Conjunto (`create_ad_set`) | Botão do criativo | `link_url` do criativo |
| --- | --- | --- | --- |
| WhatsApp | `optimization_goal: CONVERSATIONS`, `destination_type: WHATSAPP`, `promoted_object: {kind: page}` | `WHATSAPP_MESSAGE` (`app_destination` padrão `WHATSAPP`) | `https://api.whatsapp.com/send` |
| Messenger | `destination_type: MESSENGER` | `MESSAGE_PAGE` (padrão `MESSENGER`) | `https://fb.com/messenger_doc/` |
| Instagram Direct | `destination_type: INSTAGRAM_DIRECT` | `INSTAGRAM_MESSAGE` (padrão `INSTAGRAM_DIRECT`) | `https://www.instagram.com` |
| Vários apps | `destination_type: MESSAGING_*` (por exemplo `MESSAGING_INSTAGRAM_DIRECT_MESSENGER_WHATSAPP`) | botão de mensagem com `app_destination` explícito | conforme o app |
| Ligação | `optimization_goal: QUALITY_CALL`, `destination_type: PHONE_CALL` | `CALL_NOW` com `phone_number` E.164 | página do negócio (o número vira `tel:`) |

As combinações WhatsApp (`CONVERSATIONS` + `WHATSAPP` + `promoted_object` de Página) e ligação (`QUALITY_CALL` + `PHONE_CALL`) foram aceitas pela Meta numa validação real com `validate_only`. As demais seguem a documentação do servidor (`docs/SETUP.md`): valide antes.

Limites:

- Botões de mensagem e `CALL_NOW` não existem em criativos `flexible_image` nem `catalog`; em `placement_customized` o botão é só o tipo, sem mensagem nem ligação.
- Vídeo com botão de mensagem não aceita `display_link` (a chamada é recusada).
- Campos de administração da conta do WhatsApp Business (`whatsapp_business*`) ficam fora: o servidor recusa.
- Se o conjunto mistura posicionamentos de mensagem do Facebook e do Instagram, a Meta pode pedir um destino múltiplo (`MESSAGING_*`).

## 1. Campanha

O objetivo abaixo é um ponto de partida para conversas; confirme com a validação.

<!-- tool: create_campaign -->
```json
{"ad_account_id": "act_<ID>", "name": "[Cliente] WhatsApp", "objective": "OUTCOME_ENGAGEMENT", "budget": {"kind": "ad_set_level", "share_across_ad_sets": false}, "status": "PAUSED"}
```

## 2. Conjunto de WhatsApp

<!-- tool: create_ad_set -->
```json
{
  "ad_account_id": "act_<ID>",
  "campaign_id": "<CAMPAIGN_ID>",
  "name": "WhatsApp - Campinas 20 km",
  "optimization_goal": "CONVERSATIONS",
  "billing_event": "IMPRESSIONS",
  "destination_type": "WHATSAPP",
  "promoted_object": {"kind": "page", "page_id": "<PAGE_ID>"},
  "budget": {"kind": "daily", "amount": 3000},
  "bid": {"strategy": "LOWEST_COST_WITHOUT_CAP"},
  "targeting": {
    "geo_locations": {"cities": [{"key": "<CITY_KEY>", "radius": 20, "distance_unit": "kilometer"}]},
    "age_min": 25,
    "targeting_automation": {"advantage_audience": false}
  },
  "status": "PAUSED"
}
```

Validação crua equivalente (primeiro uso):

<!-- tool: build_mutation_plan -->
```json
{
  "reason": "Validar conjunto de WhatsApp antes de criar",
  "action": {
    "type": "create",
    "resource_type": "ad_set",
    "ad_account_id": "act_<ID>",
    "fields": {
      "name": "WhatsApp - Campinas 20 km",
      "campaign_id": "<CAMPAIGN_ID>",
      "optimization_goal": "CONVERSATIONS",
      "billing_event": "IMPRESSIONS",
      "destination_type": "WHATSAPP",
      "promoted_object": {"page_id": "<PAGE_ID>"},
      "daily_budget": 3000,
      "bid_strategy": "LOWEST_COST_WITHOUT_CAP",
      "targeting": {"geo_locations": {"countries": ["BR"]}, "age_min": 25, "targeting_automation": {"advantage_audience": 0}},
      "status": "PAUSED"
    }
  }
}
```

No plano cru, `promoted_object.whatsapp_phone_number` é aceito; qualquer chave com `whatsapp_business` é recusada.

## 3. Criativo de WhatsApp (imagem)

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "WhatsApp - imagem 1",
  "content": {
    "kind": "image",
    "page_id": "<PAGE_ID>",
    "instagram_user_id": "<IG_USER_ID>",
    "image": {"kind": "hash", "hash": "<IMAGE_HASH>"},
    "link_url": "https://api.whatsapp.com/send",
    "primary_text": "Tire suas dúvidas direto no WhatsApp.",
    "headline": "Fale com a gente",
    "call_to_action": {"button": "WHATSAPP_MESSAGE"}
  }
}
```

Validação crua do mesmo criativo:

<!-- tool: build_mutation_plan -->
```json
{
  "reason": "Validar criativo de WhatsApp",
  "action": {
    "type": "create",
    "resource_type": "ad_creative",
    "ad_account_id": "act_<ID>",
    "fields": {
      "name": "WhatsApp - imagem 1",
      "object_story_spec": {
        "page_id": "<PAGE_ID>",
        "link_data": {
          "image_hash": "<IMAGE_HASH>",
          "link": "https://api.whatsapp.com/send",
          "message": "Tire suas dúvidas direto no WhatsApp.",
          "name": "Fale com a gente",
          "call_to_action": {"type": "WHATSAPP_MESSAGE", "value": {"app_destination": "WHATSAPP"}}
        }
      }
    }
  }
}
```

Com botão de mensagem dentro de `link_data`/`video_data`, o valor do botão leva só `{"app_destination": ...}`; o link fica em `link_data.link`.

Post existente da Página com botão de WhatsApp (mensagem não precisa de `link_url`):

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Post da Página - WhatsApp",
  "content": {
    "kind": "existing_post",
    "object_story_id": "<PAGE_ID>_<POST_ID>",
    "instagram_user_id": "<IG_USER_ID>",
    "call_to_action": {"button": "WHATSAPP_MESSAGE"}
  }
}
```

## 4. Messenger e Instagram Direct

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Direct - imagem 1",
  "content": {
    "kind": "image",
    "page_id": "<PAGE_ID>",
    "instagram_user_id": "<IG_USER_ID>",
    "image": {"kind": "hash", "hash": "<IMAGE_HASH>"},
    "link_url": "https://www.instagram.com",
    "primary_text": "Mande uma mensagem no Direct.",
    "call_to_action": {"button": "INSTAGRAM_MESSAGE"}
  }
}
```

Messenger: `"button": "MESSAGE_PAGE"` e `"link_url": "https://fb.com/messenger_doc/"`, com o conjunto em `destination_type: MESSENGER`. Para abrir outro app no mesmo botão, defina `call_to_action.app_destination` (`MESSENGER`, `WHATSAPP` ou `INSTAGRAM_DIRECT`).

## 5. Ligação

<!-- tool: create_ad_set -->
```json
{
  "ad_account_id": "act_<ID>",
  "campaign_id": "<CAMPAIGN_ID>",
  "name": "Ligações - Campinas",
  "optimization_goal": "QUALITY_CALL",
  "billing_event": "IMPRESSIONS",
  "destination_type": "PHONE_CALL",
  "promoted_object": {"kind": "page", "page_id": "<PAGE_ID>"},
  "budget": {"kind": "daily", "amount": 3000},
  "targeting": {"geo_locations": {"cities": [{"key": "<CITY_KEY>", "radius": 17, "distance_unit": "kilometer"}]}},
  "status": "PAUSED"
}
```

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Ligar agora - imagem 1",
  "content": {
    "kind": "image",
    "page_id": "<PAGE_ID>",
    "image": {"kind": "hash", "hash": "<IMAGE_HASH>"},
    "link_url": "https://example.com",
    "primary_text": "Atendimento por telefone de segunda a sexta.",
    "headline": "Ligue agora",
    "call_to_action": {"button": "CALL_NOW", "phone_number": "+5511999999999"}
  }
}
```

`phone_number` só vale com `CALL_NOW` e deve estar em E.164 (`+` e só dígitos). Use o número que o usuário informar; o do exemplo é fictício. Em `existing_post`/`instagram_media`, `CALL_NOW` não aceita `link_url`.

## 6. Anúncio

`create_ad` com o conjunto e o criativo acima, `status: PAUSED`, depois `list_ad_previews` e ativação só com o ok (ver [`campanha-completa.md`](campanha-completa.md)).
