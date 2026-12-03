# Criativos avançados, impulsionar, duplicar e mídia

Todos os tipos abaixo são `create_ad_creative` com `content.kind` diferente. Valide cada tipo com `build_mutation_plan` (`resource_type: ad_creative`) antes do primeiro uso real na conta. Criativo não entrega sozinho: depois vem `create_ad` (PAUSED) e preview.

## 1. Achar o post ou a mídia

<!-- tool: read_ad_assets -->
```json
{"target": {"kind": "page_posts", "page_id": "<PAGE_ID>"}, "options": {"page_size": 10}}
```

<!-- tool: read_ad_assets -->
```json
{"target": {"kind": "instagram_media", "instagram_user_id": "<IG_USER_ID>"}, "options": {"page_size": 10}}
```

Outros alvos: `page_instagram_accounts` (IG ligado à Página), `partnership_media` (conteúdo de parceiro autorizado), `instagram_media_detail`, `page_photos`, `page_videos`.

## 2. Post existente da Página (`existing_post`)

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Post da Página - saiba mais",
  "content": {
    "kind": "existing_post",
    "object_story_id": "<PAGE_ID>_<POST_ID>",
    "instagram_user_id": "<IG_USER_ID>",
    "call_to_action": {"button": "LEARN_MORE"},
    "link_url": "https://example.com/oferta"
  }
}
```

`instagram_user_id` também roda o post no Instagram. Botões de mensagem e `NO_BUTTON` não pedem link; `CALL_NOW` usa `phone_number`; os outros botões pedem `link_url`.

## 3. Mídia do Instagram (`instagram_media`)

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Reel do IG",
  "content": {
    "kind": "instagram_media",
    "source_instagram_media_id": "<IG_MEDIA_ID>",
    "instagram_user_id": "<IG_USER_ID>",
    "page_id": "<PAGE_ID>"
  }
}
```

Conteúdo de criador (parceria) com a mídia autorizada:

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Parceria - reel do criador",
  "content": {
    "kind": "instagram_media",
    "source_instagram_media_id": "<CREATOR_MEDIA_ID>",
    "page_id": "<PAGE_ID>",
    "partnership": {"sponsor_page_id": "<PAGE_ID>", "sponsor_instagram_user_id": "<IG_USER_ID>", "identity_display": "BOTH"}
  }
}
```

`partnership` exige `page_id`. Permissões de parceria: `list_branded_content_ad_permissions` / `grant_branded_content_ad_permission` (grupo `business`; exigem `instagram_branded_content_ads_brand`).

## 4. Anúncio de parceria por código (`partnership_ad_code`)

O criador gera o código no Instagram e passa para a marca. O código não é token: o servidor recusa tokens Meta (`EAA...`) e do Instagram (`IGAA`, `IGQV`, `IGQW`).

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Parceria - código do criador",
  "content": {
    "kind": "partnership_ad_code",
    "page_id": "<PAGE_ID>",
    "ad_code": "<AD_CODE>",
    "partnership": {"sponsor_page_id": "<PAGE_ID>", "sponsor_instagram_user_id": "<IG_USER_ID>", "identity_display": "FIRST_ONLY"}
  }
}
```

Validação crua: o código só é aceito na chave exata `instagram_boost_post_access_token`, dentro de `branded_content` no topo dos campos de `ad_creative` (ou em `creative.branded_content` quando o criativo vai inline num `ad`). Em qualquer outro caminho, como `object_story_spec.branded_content`, é recusado. Previews mascaram o código.

<!-- tool: build_mutation_plan -->
```json
{
  "reason": "Validar anúncio de parceria por código",
  "action": {
    "type": "create",
    "resource_type": "ad_creative",
    "ad_account_id": "act_<ID>",
    "fields": {
      "name": "Parceria - código do criador",
      "object_id": "<PAGE_ID>",
      "branded_content": {"ad_format": 2, "instagram_boost_post_access_token": "<AD_CODE>"},
      "facebook_branded_content": {"sponsor_page_id": "<PAGE_ID>"},
      "instagram_branded_content": {"sponsor_id": "<IG_USER_ID>"}
    }
  }
}
```

## 5. Mídia por posicionamento (`placement_customized`)

2 a 10 imagens **ou** 2 a 10 vídeos. Cada asset lista `placements` com `publisher_platforms` e as posições de cada plataforma escolhida; no máximo um asset sem `placements` (cobre o resto); uma posição só pode estar em um asset. Botão só por tipo (sem mensagem ou ligação). A Meta não aceita isso com post existente pela API.

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "PAC 1:1 feed + 9:16 stories",
  "content": {
    "kind": "placement_customized",
    "page_id": "<PAGE_ID>",
    "instagram_user_id": "<IG_USER_ID>",
    "link_url": "https://example.com/oferta",
    "primary_texts": ["Agende sua avaliação."],
    "headlines": ["Avaliação gratuita"],
    "call_to_action": "LEARN_MORE",
    "media": {
      "kind": "images",
      "assets": [
        {"image": {"kind": "hash", "hash": "<IMAGE_HASH_1X1>"}, "placements": {"publisher_platforms": ["facebook", "instagram"], "facebook_positions": ["feed"], "instagram_positions": ["stream"]}},
        {"image": {"kind": "hash", "hash": "<IMAGE_HASH_9X16>"}, "placements": {"publisher_platforms": ["facebook", "instagram"], "facebook_positions": ["story", "facebook_reels"], "instagram_positions": ["story", "reels"]}}
      ]
    }
  }
}
```

Vídeos: `"media": {"kind": "videos", "assets": [{"video_id": "<VIDEO_ID>", "thumbnail_url": "https://example.com/thumb.jpg", "placements": {...}}, ...]}`.

## 6. Multimídia (`multi_media`)

2 a 10 imagens e vídeos distintos; o primeiro é a mídia principal. Cada item pode excluir posições por plataforma e ter seu `destination_url`. `primary_texts` e `headlines` (pelo menos um de cada) são testados entre as mídias. Vídeo precisa de `thumbnail_url`; vídeo como primeira mídia exige `call_to_action`.

<!-- tool: create_ad_creative -->
```json
{
  "ad_account_id": "act_<ID>",
  "name": "Multimídia - 2 imagens + vídeo",
  "content": {
    "kind": "multi_media",
    "page_id": "<PAGE_ID>",
    "instagram_user_id": "<IG_USER_ID>",
    "link_url": "https://example.com/oferta",
    "primary_texts": ["Agende sua avaliação.", "Atendimento de segunda a sábado."],
    "headlines": ["Avaliação gratuita"],
    "call_to_action": {"button": "LEARN_MORE"},
    "media": [
      {"kind": "image", "hash": "<IMAGE_HASH_1>"},
      {"kind": "image", "hash": "<IMAGE_HASH_2>", "destination_url": "https://example.com/oferta-2"},
      {"kind": "video", "video_id": "<VIDEO_ID>", "thumbnail_url": "https://example.com/thumb.jpg", "placement_customizations": [{"publisher_platform": "instagram", "placement_exclusions": ["profile_feed"]}]}
    ]
  }
}
```

## 7. Impulsionar post do Instagram (`boost_instagram_post`)

Cria campanha, conjunto, criativo e anúncio numa chamada, todos `PAUSED`. Objetivos: `OUTCOME_ENGAGEMENT`, `OUTCOME_TRAFFIC` (com `call_to_action` vai para o site; sem ele e com `instagram_only: true`, para o perfil) e `OUTCOME_AWARENESS`.

<!-- tool: boost_instagram_post -->
```json
{
  "ad_account_id": "act_<ID>",
  "instagram_user_id": "<IG_USER_ID>",
  "source_instagram_media_id": "<IG_MEDIA_ID>",
  "page_id": "<PAGE_ID>",
  "objective": "OUTCOME_TRAFFIC",
  "call_to_action": {"button": "LEARN_MORE", "link_url": "https://example.com/oferta"},
  "budget": {"kind": "daily", "amount": 2000},
  "duration_days": 7,
  "countries": ["BR"],
  "age_min": 25,
  "age_max": 55,
  "name": "Boost reel novembro"
}
```

- `status: "ACTIVE"` exige `apply_acknowledgement: "APPLY_LIVE_META_ADS_CHANGES"`, só depois do ok.
- **Falha parcial**: não é atômico nem desfaz sozinho. A resposta traz os IDs criados, o passo que falhou, os `not_attempted` e o erro. Mostre ao usuário, confira no Gerenciador e só então decida: completar os passos que faltam com as tools individuais (`create_ad_set`, `create_ad_creative`, `create_ad`) ou repetir. Repetir sem conferir duplica a campanha.
- Alternativa oficial (`ads_boost_ig_post`) só existe com `META_ADS_OFFICIAL_WRITES=on`.

## 8. Duplicar (`duplicate_ad_object`)

1 a 20 cópias de campanha, conjunto ou anúncio, uma requisição por cópia, em sequência; cópias `PAUSED` por padrão.

<!-- tool: duplicate_ad_object -->
```json
{
  "apply_acknowledgement": "APPLY_LIVE_META_ADS_CHANGES",
  "copies": 3,
  "source": {"object_type": "ad_set", "ad_account_id": "act_<ID>", "ad_set_id": "<AD_SET_ID>", "deep_copy": true, "status": "PAUSED", "rename": {"strategy": "ONLY_TOP_LEVEL_RENAME", "suffix": " - cópia"}}
}
```

- Os campos de `source` são os de `clone_campaign`, `clone_ad_set` ou `clone_ad` (`target_campaign_id`, `target_ad_set_id`, `name_suffix`, `start_time`/`end_time`).
- **Falha parcial**: para na primeira falha, sem repetir. O resultado vem marcado como erro, com os IDs já criados e `failed_index` (base zero). Repetir cria mais cópias: confira antes e peça só as que faltam.
- Cada cópia faz duas requisições (verificação e cópia) no limite da conta; cópia profunda síncrona copia no máximo 3 anúncios filhos.
- Uma cópia só: `clone_campaign`, `clone_ad_set`, `clone_ad`.

## 9. Upload de mídia

Imagem local (relativa a `META_MEDIA_ROOT`, JPEG/PNG até 15 MiB):

<!-- tool: upload_ad_image_asset -->
```json
{"ad_account_id": "act_<ID>", "source": {"kind": "local_file", "relative_path": "cliente/oferta-1x1.jpg"}}
```

Imagem por URL pública (o servidor baixa em memória: só `https`, sem credenciais na URL, sem redirecionar para `http`, hosts privados/loopback bloqueados, 15 MiB, `Content-Type` e bytes de JPEG/PNG conferidos; o token nunca vai para a origem):

<!-- tool: upload_ad_image_asset -->
```json
{"ad_account_id": "act_<ID>", "source": {"kind": "https_url", "url": "https://cdn.example.com/oferta-9x16.png"}}
```

Copiar imagem de outra conta (sem baixar):

<!-- tool: upload_ad_image_asset -->
```json
{"ad_account_id": "act_<ID>", "source": {"kind": "existing_account_image", "source_ad_account_id": "act_<OTHER_ID>", "image_hash": "<IMAGE_HASH>"}}
```

Vídeo (local MP4/MOV até 512 MiB, ou URL `https` que a Meta baixa direto):

<!-- tool: upload_ad_video_asset -->
```json
{"ad_account_id": "act_<ID>", "source": {"kind": "https_url", "url": "https://cdn.example.com/video-9x16.mp4"}, "name": "Vídeo 9x16 novembro"}
```

- O retorno traz o hash da imagem ou o `video_id` para usar nos criativos.
- Mídia de Página (IDs de foto/vídeo para Instant Experience ou formulário): `upload_page_ad_media` (`media_kind`, `page_id`, `source`); fica não publicada e exige `pages_manage_posts`.
- Remover: `delete_ad_media` com `removal_acknowledgement: "CONFIRM_META_ADS_REMOVALS"`, depois de conferir que nenhum criativo usa a mídia.
- Erros: `MEDIA_ROOT_REQUIRED` (sem `META_MEDIA_ROOT`), `UNSAFE_MEDIA_SOURCE` (URL/caminho inseguro), `MEDIA_TOO_LARGE`, `UNSUPPORTED_MEDIA`, `MEDIA_UNAVAILABLE`.
