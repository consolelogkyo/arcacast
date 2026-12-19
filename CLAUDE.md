# CLAUDE.md — Guia de Contexto e Decisões Técnicas do ArcaCast

Este arquivo documenta as decisões arquiteturais, otimizações e invariantes críticas do **ArcaCast (v1.3.0)** para manter continuidade entre sessões de desenvolvimento (Claude, Antigravity/Gemini, outros agentes ou devs).

> **Regra de handoff:** toda mudança relevante atualiza **este arquivo** (o porquê) e o **`docs/CHANGELOG.md`** (o quê, versão mais nova no topo). Antes de mexer, leia os dois e confirme o estado real compilando e testando (comandos na seção 4).

---

## 1. Propósito e Regras de Ouro do Projeto
- **O que é:** Aplicativo desktop P2P (Windows 10 2004+ / Windows 11) para compartilhamento de tela em grupo + isolamento granular de áudio por aplicativo, criado para substituir o screen share do Discord entre amigos (~10–15 pessoas).
- **Custo Zero / Sem Backend Próprio:** Nenhuma conta, banco de dados central ou servidor TURN/SFU pago. Identidade = chave local `ed25519` (`EndpointId` do `iroh`). Sinalização inicial via DNS/relays gratuitos da n0; **mídia sempre P2P direta ou via árvore P2P entre os próprios participantes**.
- **Autonomia:** o usuário final não deve precisar criar conta, abrir porta no roteador nem configurar nada fora do app.

---

## 2. Histórico de Modificações (v0.2 → v1.3.0) e Por Que Foram Feitas

### A. Prévia Local do Host em 60 FPS (Zero-Copy) & Corte de Carga em GPU/CPU (v0.3.0)
- **Problema na v0.2:** A prévia de quem transmitia era gerada a **1 FPS** copiando a textura nativa inteira (8–33 MB) para RAM com `CopyResource` + `Map(D3D11_MAP_READ)` síncrono dentro da thread crítica `arca-video`, com downscale e JPEG na CPU e Base64 via JSON IPC. Retorno visual travado e *pipeline stalls* de GPU a cada 1 s.
- **Solução (`crates/arca-engine/src/host.rs`, `src-tauri/src/commands.rs`, `src/views/Room.tsx`):**
  - Removido o `Downscaler` da thread de captura/encode.
  - Os pacotes já codificados pelo `HwEncoder` vão via `HostPreviewSink` → `Channel<Response>` binário para o `VideoPlayer` WebCodecs local (60 FPS decodificados por GPU).
  - Botão **Ocultar prévia** e desligamento automático da prévia quando a janela vai para a bandeja (`window-visibility = false`).
  - ~~Encode `original` sob demanda~~ (removido na v0.5.0): pausar o encoder sem espectadores e sem prévia fazia a prévia congelar e a telemetria mostrar 0 fps com a tela mudando. Hoje a camada original é codificada sempre enquanto a transmissão existe; a camada 480p continua sob demanda.

### B. Miniaturas, Processos de Áudio e Overlay `AO VIVO` (v0.3.0)
- **Miniaturas em GPU (`crates/arca-capture/src/video/snapshot.rs` + `src/views/Setup.tsx`):** `Downscaler` usa `ID3D11VideoProcessor` para reduzir a `480×270` (~500 KB) **antes** do `Map(READ)` (fallback CPU automático), reaproveita `D3D + Downscaler` em `AppState.thumb_gpu`, e o Setup captura sequencialmente só a aba visível (`Janelas` ou `Telas`).
- **Cache da Tabela de Processos (`crates/arca-capture/src/process.rs` + `audio/sessions.rs`):** `ProcessTable::cached()` mantém o snapshot por 2,5 s (atualiza na hora se surgir um PID inédito) em vez de `CreateToolhelp32Snapshot` a cada 350 ms.
- **Overlay sob demanda + DPI (`src-tauri/src/overlay.rs`):** a janela `overlay` só existe durante a transmissão (antes ficava 24/7, ~60–120 MB), usa `scale_factor()` físico e só chama `set_position`/`emit_to` quando algo muda.

### C. Salas em Grupo Multi-Streamer (até 2 transmissões simultâneas) (v0.3.0)
- **Por que:** no Discord o grupo fica numa sala onde qualquer um pode puxar a transmissão (ou 2 transmitirem juntos) sem trocar de código.
- **Como (`crates/arca-proto`, `crates/arca-net/src/room.rs`, `src/views/Room.tsx`):**
  - ALPN `arcacast/room/1` (`RoomHost` / `RoomClient`) coordena membros, aprovação de entrada (`Open` / `ContactsOrAsk` / `AskAll`), `common_codecs` e até **`MAX_ROOM_STREAMS = 2`** transmissões.
  - O vídeo nunca passa pelo coordenador: cada streamer serve seu próprio `MediaHost` P2P. O campo `origin: [u8; 32]` em `Control::Hello` permite que um nó transmita e repasse streams de amigos na mesma porta QUIC (`AppState.viewers: HashMap<EndpointId, ViewerEntry>`).
  - **Parar minha tela** encerra só o `HostSession` (continua na sala); **Fechar/Sair** desconecta. Visualização **lado a lado** ou foco individual.

### D. Rede P2P, CGNAT Brasileiro e Consumo de Banda (v0.3.0, ajustado na v0.4.0)
- **Bloqueio de vídeo em relay público + ponte anti-CGNAT (`crates/arca-net/src/media.rs`):** depois da janela de *hole punching* (`HOLEPUNCH_GRACE = 3,2 s`), `is_relay_blocked()` pausa a mídia pelo relay da n0 e redireciona (`Control::Redirect`) o espectador para outro participante com caminho UDP direto. Antes, em CGNAT simétrico o app tentava mandar 7–12 Mbps por um relay nos EUA.
  - *v0.4.0:* quem estava bloqueado e consegue caminho direto depois do prazo agora **pede keyframe na hora** (antes ficava com tela preta até o próximo GOP, ~3 s).
- **`relay_slots` na árvore (*v0.5.0: obrigatório, `AUTO_RELAY_SLOTS = 2` em `commands.rs`*):** a sala só escala para 10–15 pessoas se os espectadores repassarem; com a opção desligada por todos, o upload inteiro caía em quem transmite. Não há mais escolha na UI; `Store.relay_slots` ficou só para ler arquivos antigos. `ViewerSlot::free_slots()` subtrai filhos diretos ativos; repassadores nunca aceitam acima de `max_direct`.
- **Anti-Keyframe Storm:** `KEYFRAME_COOLDOWN = 1,2 s` (exceto pedidos forçados por troca de formato/camada).
- **Envio sem Head-of-Line Blocking:** `video_writer` manda até 4 quadros concorrentes, cada um num stream QUIC, e faz `reset` do que passar do prazo.
  - ⚠️ **Os números de rede e ABR desta seção (prazo, reordenação, limites do ABR) são históricos; os atuais estão na seção N (v1.2.0).**
  - *v0.4.0:* o prazo agora é `max(450 ms, 3 × RTT)` até 900 ms, e o **quadro mais antigo tem prioridade** (antes o mais novo tinha, o que fazia o anterior chegar por último ou estourar o prazo sob congestionamento).
- **Janela de reordenação no receptor:** *v0.4.0:* `1,5 × RTT + 25 ms`, entre 60 e 350 ms, recalculada a cada 0,5 s, segurando até 24 quadros. Os 35 ms fixos da v0.3 descartavam quadros que só esperavam uma retransmissão QUIC (≥ 1 RTT), causando congelamentos e pedidos de keyframe em internet real.
- **Troca `ORIGINAL ↔ 480p` ao vivo (`Control::SetLayer`) + DTX de áudio:** na mesma conexão QUIC, sem reconectar; `audio_loop` suprime pacotes após 5 frames de silêncio digital (100 ms).
- **ABR em dois níveis (`AbrController` em `crates/arca-engine/src/host.rs`) — *reescrito na v0.4.0*:**
  - O vídeo é codificado uma vez só; na v0.3, um único espectador com Wi-Fi ruim derrubava o bitrate de todos.
  - Agora, se **a minoria** dos espectadores diretos (numa sala com 2+) mostra congestionamento (RTT > 2,1× o mínimo + 45 ms, ≥ 3 descartes/s ou > 6 quadros atrasados) por 2 s seguidos, **só eles** vão para 480p (`MediaHost::auto_set_layer` + `Control::LayerChanged { auto: true }`). A UI deles mostra `480p · AUTO` e um aviso com **Voltar para original**.
  - Se **a maioria** (ou o único espectador) congestiona, o gargalo provavelmente é o upload de quem transmite: reduz o bitrate da original (−18 %/s até 35 % do alvo, sobe `alvo/12` após 3 s limpos).
  - Quem foi rebaixado volta para a original após 30 s limpos (60, 120, 240 s nas vezes seguintes). Escolha manual do espectador é respeitada por 90 s. Repassadores com filhos nunca são rebaixados (os filhos dependem da camada original repassada).

### E. Compatibilidade Multi-GPU (AMD / NVIDIA / Intel) e Hot-Swap de Áudio (v0.3.0)
- **`crates/arca-codec/src/video.rs`:** tenta `LowDelayVBR` → `PeakConstrainedVBR` → `UnconstrainedVBR` → `CBR` (o NVENC rejeita `LowDelayVBR` em vários drivers), injeta `MF_MT_MPEG_SEQUENCE_HEADER` (SPS/PPS) em keyframes H.264 quando necessário e cai para o **encoder H.264 de software do Windows** se não houver hardware. Se entrar alguém sem AV1/HEVC, cai para H.264.
- **`crates/arca-capture/src/audio/render.rs`:** `AudioPlayer` monitora `AUDCLNT_E_DEVICE_INVALIDATED` e o endpoint padrão a cada 1,5 s, reabrindo o áudio quando o espectador troca de fone/caixa.
- ⚠️ Só AMD foi testada em hardware real até agora; NVIDIA e Intel seguem sem validação.
- **Baixa latência que vira gargalo (*v1.1.0*, `encoder_bound` / `NO_LOW_LATENCY` em `host.rs`, `EncoderConfig::low_latency`):** com `MF_LOW_LATENCY` + `AVLowLatencyMode`, o MFT da AMD (RX 9070 XT) só pede o próximo quadro depois de devolver o anterior (1 em voo). Com tão pouca carga a placa baixa o clock do encoder, cada quadro passa de ~5,5 ms para ~27 ms, e a transmissão cai para ~26 fps com a fonte em 45, ~20 s depois de começar (ou em ~3 s com a placa "quente"). Sem baixa latência o MFT aceita 3 quadros, fica em ~12 ms por quadro e acompanha a fonte; o atraso captura→chegada **caiu** de ~47 para ~22 ms. CBR com baixa latência não resolve. `Flush` do contexto D3D depois da conversão também não. Como NVIDIA/Intel não foram testadas, o modo normal continua começando com baixa latência; se por 3 s seguidos o encoder for o gargalo (codifica < 80 % do que a fonte entrega e ocupa > 80 % do intervalo entre quadros), a original é recriada sem baixa latência (1 keyframe), a 480p também, e a placa fica lembrada até fechar o app (próxima transmissão já começa sem). Para medir: `arca stream host` numa janela de padrão de teste por 60 s+ e olhar `fps` vs `fonte` e `enc`.

### F. Instância Única, Modal ao Fechar, Sons e Ícones de Perfil (v0.3.1)
- **Instância única (`src-tauri/src/single_instance.rs`):** Mutex + Event nomeados (`Local\ArcaCast_SingleInstance_*`); abrir de novo foca a janela existente. Respeita `ARCA_PROFILE` para testes multi-instância.
- **Escolha ao fechar (`CloseAction` em `store.rs` + `CloseModal.tsx`):** `×`/`Alt+F4` pergunta entre **Minimizar nos ícones ocultos** e **Fechar tudo**, com "Lembrar minha escolha" editável em **Ajustes**.
- **Sons (`src/sfx.ts`):** Web Audio API sem arquivos externos (sala, amigos, transmissão, pedidos, erros), volume/mute em Ajustes. *v0.5.0:* o som de clique em botões foi removido a pedido do dono do projeto; não reintroduzir.
- **Ícones de perfil (`src/avatars.tsx`):** 12 ícones codificados junto à cor (`"#FF5500:astronaut"`), propagados via P2P sem quebrar `store.json` antigo.

### G. Prévia Instantânea, Modos Simplificados e Ajustes de UX (v0.3.2)
- **Fix AMD + prévia instantânea (`crates/arca-codec/src/video.rs`, `crates/arca-engine/src/host.rs`, `src/player.ts`):** em GPUs AMD (ex.: RX 9070 XT), reaplicar `ICodecAPI` após `SetOutputType`/`SetInputType` ou não forçar `MF_TRANSFORM_ASYNC_UNLOCK` travava a fila `METransformNeedInput` (0 fps). O `HwEncoder` desbloqueia `MF_TRANSFORM_ASYNC_UNLOCK` em MFTs de hardware e aplica `ICodecAPI` só antes de `SetOutputType`. O `HostSession` codifica o quadro #0 na abertura, guarda `last_idr` + `last_nv12` (reemite keyframe em janela estática) e o `VideoPlayer` enfileira pacotes durante o `await` do `VideoDecoder`. A abertura da prévia caiu de ~30–50 s para praticamente instantânea (observado em teste local; não há medição automatizada).
- **Modos simplificados (`Navegação/Leitura`, `Games`, `Filmes`)** em `Setup.tsx`/`Room.tsx`, seletor de Qualidade (`720p`, `1080p`, `Nativa`) sempre visível, telemetria e sliders atrás de **Opções avançadas**.
- **Avatar:** `cat`, `rocket`, `planet` redesenhados com `<mask>`; seletor abre ao clicar na foto (badge de lápis).
- **Som de clique** (`bandpass` + grave de 12 ms) e volume padrão **50 %**.
- **Monitor principal primeiro** (`crates/arca-capture/src/video/targets.rs`).

### H. v0.4.0 — Rede ligada ao RTT, ABR por espectador e nova abertura
- Itens de rede e ABR detalhados na seção **D** (marcados *v0.4.0*).
- **`PROTOCOL_VERSION = 4`** por causa da nova mensagem `Control::LayerChanged`. Versões diferentes recusam a conexão com "atualize o ArcaCast" (todos na sala precisam da mesma versão).
- **Nova animação de abertura (`src/components/BootSplash.tsx` + seção "Abertura" de `styles.css`, ~3,3 s):** grade de pontos com varredura, "A" desenhado em traço e preenchido, ponto laranja que cai e pulsa, anéis de sinal, malha P2P (nós em órbita, linhas e pacotes indo e voltando), letras com desfoque em cascata, barra segmentada com status (`INICIANDO NÓ P2P` → `ENCODER DE HARDWARE` → `PRONTO`) e íris abrindo a partir do emblema para revelar o Hub. Só CSS (`transform`/`opacity`/`stroke`), a barra de título fica clicável, e com "Efeitos de animação" do Windows desligados vira um fade de ~0,5 s. Tempos em `BOOT_REVEAL_MS` / `BOOT_TOTAL_MS`.
  - Decisão do dono do projeto: a abertura longa é parte da identidade do app; manter entre 2,5 e 3,5 s.

### I. v0.5.0 — Encoder que não trava, webcam, pedidos de amizade e PiP por tela
- **Watchdog do encoder (`Layer::stalled` em `crates/arca-engine/src/host.rs`):** em uso real a transmissão às vezes ficava em 0 fps / 0 Mbps com a fonte gerando quadros (o MFT assíncrono parava de emitir `METransformNeedInput`, ou emitia `MEError`, que era ignorado). Agora, se um quadro espera o encoder aceitar por mais de 2,5 s, ou quadros entram sem nenhum sair por mais de 2,5 s, a camada é recriada na hora com a última textura NV12 (prévia e espectadores voltam com keyframe). 2º travamento em 90 s → H.264; 3º → encoder de software (`HwEncoder::new_software`). A camada 480p travada é descartada e recriada no ciclo seguinte. O `event_loop` do encoder trata `MEError`. "Entrou sem sair" só conta se entraram quadros novos depois, porque alguns encoders seguram 1 quadro com a tela parada.
- **Webcam (`crates/arca-capture/src/video/camera.rs`):** `CaptureTarget::Camera { id, name }` (id = link simbólico do dispositivo). `VideoSource` escolhe entre WGC e câmera; o `CameraCapture` lê com Source Reader numa thread própria (RGB32 via `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING`) e sobe para uma textura BGRA, então o resto do pipeline não muda. Sem miniatura no Setup (abrir a câmera a cada atualização acenderia a luz dela). ⚠️ Não há webcam na máquina de desenvolvimento: só a listagem foi testada.
- **Pedidos de amizade (`crates/arca-net/src/presence.rs` + `state.rs`/`commands.rs`), sem mudar o protocolo:** quem não é contato tem a conexão fechada com o motivo `not a contact`; quem discou percebe isso e marca `PeerState::awaiting` (pedido entregue). O receptor guarda os pedidos em `AppState.friend_requests` (`list_friend_requests` / `respond_friend_request`); aceitar = adicionar de volta, recusar = `Store.ignored`. `Contact.confirmed` (`serde(default = true)` para contatos antigos) vira `true` na primeira conexão completa; enquanto for `false`, a UI mostra "Pedido enviado".
- **PiP por transmissão (`src/views/PipWindow.tsx`, `Room.tsx`):** janela `pip-<código>` criada pelo frontend (`WebviewWindow`, sem bordas, sempre no topo) que reabre a recepção daquela tela; a sala tira a tela da grade e mostra "Trazer de volta". Ao fechar a janela, a recepção dela é parada antes de o bloco da sala reconectar. `capabilities/default.json` inclui `pip-*` e `core:webview:allow-create-webview-window`. Arrastar: `src/windowDrag.ts` (`startDragging` no mousedown fora de controles).
- **Áudio por app (`audio/sessions.rs`):** inclui apps com janela visível (o process loopback funciona antes de o app tocar) e exclui descendentes do próprio processo (o WebView2 do ArcaCast).
- **Prévia sempre viva:** o encoder original nunca pausa (ver seção A). `subscribe_host_preview`/`stop_host_preview` recebem um token; um `stop` de um bloco de prévia antigo não desliga a assinatura nova. O `LocalPreviewTile` se reassina se ficar 2 s sem quadros enquanto o host reporta fps > 0.
- **Repasse obrigatório:** ver seção D (`AUTO_RELAY_SLOTS`).
- **UX:** botões de destaque secundário são brancos com texto preto (`.btn.light`, `.btn.on-btn`, `.btn.danger` com ícone vermelho). O dono do projeto vetou fundo translúcido com texto colorido ("cara de feito por IA") e também texto laranja/vermelho no botão branco. Não mexer em elementos que ele não pediu (ex.: `.icon-btn.on` de participantes ficou como era).

### J. v1.0.0 — Atualização pelo GitHub e instalador próprio
- **Por que:** o dono do projeto quer distribuir pelo GitHub (1.0.0, depois 1.0.1, 1.1.0...) e que os amigos recebam as versões sozinhos, como na Babi e no Symbiosis. Como todos na sala precisam de protocolo compatível, atualizar sozinho também evita a sala "rachar" entre versões.
- **Como (`src-tauri/src/updater.rs`, cópia do esquema da Babi):** `tauri-plugin-updater` lê `https://github.com/consolelogkyo/arcacast/releases/latest/download/latest.json`. Duas verificações: assinatura Ed25519 (chave pública em `tauri.conf.json > plugins.updater.pubkey`) e SHA-256 do `latest.json` (adicionado por `scripts/add-sha256.mjs`). Instalação `passive` (o NSIS fecha e reabre o app).
- **Quando (`App.tsx` + `components/UpdateModal.tsx`):** procura 6 s depois de abrir e a cada 4 h. Fora de sala, com "Atualizar sozinho" (padrão, `Store.auto_update`), abre o aviso com contagem de 8 s e instala; "Depois" adia até reabrir o app. **Nunca atualiza dentro de uma sala** (derrubaria a transmissão de todo mundo); lá só aparece o selo na barra de título.
- **Publicação de versões:** só o dono do projeto publica. O procedimento e a localização da chave de assinatura ficam em `RELEASE.local.md` na máquina dele (ignorado pelo git, nunca no repositório). Não documente esse processo em arquivos versionados.
- **Instalador:** NSIS por usuário (sem administrador), em português, ícone do app e imagens `src-tauri/installer/sidebar.bmp` (164×314) e `header.bmp` (150×57), geradas por `installer/make-images.ps1` (System.Drawing; rode de novo se mudar a marca).

### K. v1.0.1 — GPUs antigas, recuperação e diagnóstico
- **Caso real:** amigo com RX 550 (Polaris, 2017) tentou transmitir; quem assistia viu a imagem piscar 2 vezes, um chiado e depois tela preta. O monitor dele seguiu normal (não foi o driver caindo). Sem log na versão instalada, não havia como confirmar a causa. A hipótese mais provável: encoder entregando só os primeiros quadros, o watchdog recriando (cada recriação = 1 keyframe = 1 "piscada") e caindo no software em 1080p60, que afogava a CPU (vídeo parado, áudio picotado).
- **`EncoderMode` (`crates/arca-engine/src/host.rs`):** `Auto` (LowDelayVBR) → `Compat` (`EncoderConfig::compat`: CBR, sem `AVLowLatencyMode`/`MF_LOW_LATENCY`, sempre H.264) → `Software` (`SOFTWARE_MAX_HEIGHT` 720, 30 fps, até 2,5 Mbps). `build_original` desce os degraus se a criação falhar; o **autoteste** antes de `ready` exige o 1º quadro codificado em 1,5 s; durante a live, 2 travamentos em 90 s sobem um degrau. O app salva o modo (`Store.encoder_modes`, chave `D3D::adapter_key` = "placa / driver x.y.z.w") via `host_status` e o passa em `VideoSettings::learned_modes`.
- **`video_thread` tenta de novo sozinho** após erro (espera 2, 4, 8… até 10 s), recriando device D3D, captura e encoder. Cobre driver reiniciado e GPU trocada.
- **`output_size`** alinha a largura a 16.
- **Player (`src/player.ts`):** não mexe no tamanho do canvas se não mudou (isso apagava a imagem a cada erro); codec string a partir do SPS (`h264CodecFromAnnexB`); 2 erros em 15 s → `prefer-software`. Erros vão para o log via `log_ui`.
- **Salas com senha (`RoomMsg::PasswordRequired` / `RoomMsg::Password`, no fim do enum):** o anfitrião (`RoomHost::set_password`, só em memória) pede a senha depois do `Join`; acertou = aprovado (sem pedir aceitação), comparação em tempo constante, 5 erros = 10 min de bloqueio por pessoa (`PW_MAX_FAILURES`/`PW_BLOCK`). `RoomClient::connect` devolve `ERR_PASSWORD_REQUIRED` / `ERR_PASSWORD_WRONG`, que a UI transforma no pedido de senha. Para a senha não ser contornada pelo código de quem transmite, `MediaHost::set_room_only` faz a mídia aceitar só membros da sala/aprovados (e o roster deixa de anunciar "open" aos repassadores). Participante que entrou com senha marca `AppState.room_locked`, e a transmissão dele na sala também fica só para membros. **Compatibilidade:** sala sem senha nunca manda as variantes novas, então a 1.0.0 segue entrando; por isso o `PROTOCOL_VERSION` não subiu (ver invariante 5).
- **Novidades (`src/releaseNotes.ts` + `NotesModal`):** texto para o usuário, separado do CHANGELOG técnico. Toda versão nova precisa de uma entrada lá.
- **Log (`src-tauri/src/logging.rs`):** arquivo em `%APPDATA%\ArcaCast\logs\arcacast[-perfil].log`, gira em 4 MB, inclui pânicos. `diagnostics` monta o relatório de Ajustes (GPUs via DXGI com versão do driver, encoders, estado, log recente).

### L. v1.1.0 — Camada 720p no ABR (protocolo v5)
- **Por que:** com a conexão de um espectador ruim na original 1080p, o ABR mandava direto para 480p, uma queda grande demais para quem só precisava de um pouco menos de banda. Pedido (contribuição externa): degrau intermediário em 720p e volta para a original quando estabilizar.
- **Como:** `LAYER_MEDIUM = 2` em `arca-proto` (os números das camadas não seguem a ordem de qualidade; `LAYER_COUNT`, `layer_index` e `clamp_layer` cuidam dos vetores e de valores desconhecidos). O `HostSession` cria a 720p sob demanda com `OnDemandLayer` (a mesma estrutura agora cuida da 480p). `MediaHost::set_medium_available` diz se a 720p existe (original > 720p); sem ela, `served_layer` entrega a original a quem pede 720p, e quem estava na 720p é movido para a original. O `AbrController` desce um degrau por vez (original → 720p → 480p, 2 s de congestionamento por degrau) e sobe um degrau por vez a cada período limpo.
- 720p e 480p saem sempre direto da origem (repassadores só repassam a original), e quem tem filhos na árvore nunca é rebaixado.
- **Só no modo normal do encoder (`medium_possible`):** nos modos compatível e software não há 720p e o ABR desce direto para a 480p. Placa antiga (caso da RX 550, seção K) com 3 encoders ao mesmo tempo (original 60 fps + 720p 60 fps + 480p) pode travar justamente quando a rede de alguém já está ruim.
- **Bitrate da 720p segue a original:** ~45 % do bitrate *atual* da original (entre 2 e 4,5 Mbps, nunca acima de 3/4 dela), ajustado ao vivo (`OnDemandLayer::set_kbps`). Antes era fixado na criação a partir do alvo e podia passar da original quando o ABR a reduzia por upload fraco.
- A UI recebe `quality: 'original' | 'medium' | 'economy'` e `autoLayer` (antes `economy`/`autoEconomy`). `quality` é a camada **recebida**: quando o host serve uma camada diferente da pedida, manda `LayerChanged { auto: false }` (no `Hello` e no `SetLayer`), e o selo/menu seguem ela; a preferência do espectador fica no `localStorage` para a próxima conexão.

### M. v1.1.1 — Correções depois da 1.1.0
- **Janela que cresce (`wgc.rs`):** no quadro do redimensionamento, `ContentSize` já é o tamanho novo e a textura ainda é do pool antigo. O tamanho entregue é limitado ao da textura; sem isso o `VideoProcessorBlt` recebia um retângulo maior que a textura e falhava com `E_INVALIDARG`, derrubando o pipeline. Caso real: vídeo do navegador alternando tela cheia (1920×1032 ↔ 1920×1080), com dezenas de quedas por live.
- **`video_thread`:** a contagem de falhas zera se o pipeline rodou `HEALTHY_RUN` (30 s); antes, depois de 4 quedas espaçadas, toda queda esperava 10 s.
- **Descarte ≠ espera de keyframe (`media.rs`):** `ViewerSlot::resync_loss` diz se o `resync` atual veio de perda (fila cheia ou `RequestKeyframe`). Só então os quadros pulados somam em `dropped`. Entrada, troca de camada (ABR, manual ou 720p sumindo) não contam. Sem isso o ABR rebaixava em cascata 2 s depois de cada troca.
- **Carência do ABR:** `AbrViewer::settle` ignora congestionamento por `SETTLE_SECS` (3 s) depois de entrar ou trocar de camada.
- **Espectador espera o keyframe da camada:** quadros comuns de uma camada que ainda não começou ficam em `early` (até `STRAY_MAX` = 30 em `EARLY_MAX_AGE` = 1 s) e entram no `hold` quando o keyframe chega. Antes, o quadro seguinte chegando antes do keyframe (streams paralelos) gerava `RequestKeyframe` e ~1 s de tela preta na entrada; e restos da camada anterior faziam o espectador voltar para ela. Keyframe perdido de verdade não depende desse limite: o host faz `reset` do stream que estoura o prazo (ou a leitura passa de 1,2 s) e o espectador recebe isso como erro, que já manda `RequestKeyframe` na hora. Se mexer no `early`, mantenha esse caminho.
- **Câmera que não liga (`CameraProblem` em `camera.rs`):** o Windows não tem um código próprio para "privacidade negou": o mesmo `0xC00D3704` (`MF_E_HW_MFT_FAILED_START_STREAMING`) aparece com a câmera bloqueada e com ela em uso por outro app. Por isso `camera_error` lê `ConsentStore\webcam` (`HKCU`, `HKCU\...\NonPackaged` e `HKLM`, valor `Value` = `Deny`) para escolher entre `Privacy` e `Busy`. O erro tipado chega a `HostStats::error_kind` → `host_status.errorKind`; a UI mostra o texto do erro e, em `camera_privacy`, o botão que chama `open_camera_privacy` (`ms-settings:privacy-webcam`). Códigos estáveis em vez de comparar frases (ver backlog sobre `friendlyReason`).
- *v1.2.0:* o `early` passou a guardar até 120 quadros por 3 s (com ping alto são dezenas em voo).
- **Para reproduzir:** `tools/scripts/test-pattern.ps1` com um timer que alterna `ClientSize` entre 1280×720 e 1280×768 a cada 3 s + `arca stream host --window "ArcaCast Test Pattern"`; e `arca stream watch` contra ele olhando `drop=` na linha do host.

### N. v1.2.0 — Imagem lisa em rede ruim, pontes, social e troca ao vivo
Pedidos do dono do projeto a partir do uso real. Regra que ele deu para a rede: **evitar travar sempre, mesmo que custe atraso ou qualidade**.

**"Sem caminho direto neste repassador"**
- **O que é:** o vídeo só vai por caminho UDP direto (invariante 2). Quando o roteador/provedor de um dos lados não deixa (CGNAT, VPN, 4G), o host manda a pessoa para uma ponte, outro espectador. A frase aparecia quando a **ponte** também não tinha caminho direto até ela, e a mensagem da ponte virava o erro final, mesmo com a internet boa.
- **Causas no código:** a ponte recusava antes de dar tempo ao iroh (que refaz a tentativa a cada 5 s); quem voltava da ponte era mandado para a mesma ponte até a sessão cair; e a ponte recusava quem tinha acabado de entrar porque a lista da sala ainda não tinha chegado.
- **Agora:** `DIRECT_WAIT_BRIDGE` (6,5 s, cobre duas tentativas) e `DIRECT_WAIT_ROOT` (3 s); até `MAX_BRIDGES` (3) pontes por vez, a mesma só depois de `BRIDGE_RETRY` (45 s); ponte que falha devolve a pessoa ao host, que continua tentando; o espectador reconecta sem fechar a sessão. Coberto por teste em `media.rs`.
- **Limite que continua:** se ninguém na sala alcança a pessoa por caminho direto, não há imagem (sem TURN, regra de custo zero). A UI explica em linguagem comum (`PathHelp.tsx`) e tenta de novo a cada 12 s.

**Imagem lisa**
- **Controle de congestionamento próprio (`arca-net/src/congestion.rs`):** o CUBIC do QUIC corta a velocidade a cada pacote perdido; com ping alto ou Wi-Fi isso derrubava uma conexão de 30 Mbps para menos de 1. O nosso só recua com fila crescendo ou perda ≥ 10 %.
- **Relógio de reprodução (`playout.rs` + thread no `viewer.rs`):** cada quadro tem hora marcada. O atraso extra é só o que a conexão precisa (poucos ms em rede boa, até 1,5 s) e encolhe devagar. Áudio acompanha com o buffer elástico do `mixer.rs` (toca 2 % mais rápido/devagar em vez de cortar). Quem repassa não espera o relógio: repassa na chegada.
- **Congestionamento = fila parada no envio (`lag_ms`), não ping.** Medido pela confirmação de cada quadro, descontado o ping. Antes o prazo só valia até o dado entrar no buffer do QUIC (10 MB), e o host não percebia que o espectador estava vendo vídeo velho. Nunca volte a usar RTT alto como sinal de rede ruim: rebaixa quem só está longe.
- `FRAME_SEND_DEADLINE` 2,5 s; para de empilhar em `SKIP_LAG_MS` (900) e recomeça com keyframe; `STUCK_LAG_MS` (400) chama o `AbrController::relieve` na hora, sem esperar a rodada de 1 s. Reordenação: `3 × RTT + 150 ms`, entre 250 ms e 2 s.
- **ABR:** mede a banda que a conexão entregou e vai direto para o que cabe; a 480p também desce (até 350 kbps); um único espectador que não aguenta o piso da original também é rebaixado. Escolha manual vale 30 s. Nos primeiros 12 × RTT a tolerância de fila é 5 × o ping (`SendTrack::over`): a janela ainda está abrindo, e sem isso quem está longe caía para 480p logo ao entrar.
- **Medir:** `cargo test -p arca-engine --release netsim -- --ignored --nocapture --test-threads=1` (~4 min) simula seis conexões e mostra o que aparece NA TELA. ⚠️ É simulação: ainda não foi testado entre dois PCs com internet ruim de verdade.
- **Limite:** quem recebe de um repassador não pode ser rebaixado (só a original é repassada).

**Thread de vídeo que não volta (`watch_video` em `host.rs`):** o `Layer::stalled` não cobre uma chamada do driver que nunca retorna. Sem sinal de vida por 5 s, a thread é abandonada e outra começa do zero. O encerramento do encoder também roda fora dela (`TEARDOWN_WAIT`). A causa do travamento original (visto uma vez na RX 9070 XT) **não foi encontrada**; a recuperação foi provada injetando a falha.

**Trocar sem parar:** `update_host` compara o pedido com o atual e só mexe no que mudou. Áudio (`AudioRig`) entra e sai por app sem tocar no vídeo nem nos outros apps. Na UI, o `Setup` abre **por cima** da sala (a `Room` continua montada; não troque a view, isso derrubaria a prévia e as telas assistidas). Em `player.ts`, um `info` com o mesmo vídeo não pode zerar o decodificador: isso congelava todo mundo a cada mudança de áudio.

**Social (`presence.rs`, `social.rs`, `Social.tsx`)**
- **Compatibilidade:** `PRESENCE_VERSION = 6`, separada do `PROTOCOL_VERSION` (continua 5). As variantes novas de `Peer` só vão para quem anuncia ≥ 6, então 1.1.x e 1.2.0 convivem na sala. Uma 1.1.x não vê status nem recebe mensagem, e vê quem está "Offline" como online (a UI não tem como evitar).
- **Segurança das mensagens:** só entre contatos dos dois lados, pela conexão QUIC já autenticada pela chave de cada um, sem servidor no meio. Até 1000 caracteres, `clean_text` tira caracteres de controle, invisíveis e de inversão de texto, `ChatGate` limita a 15 seguidas e 2 por segundo. A UI mostra texto puro, sem HTML nem link clicável. Ficam **só na memória**, nunca no disco nem no log. Não adicione link clicável, anexo ou prévia sem rever isso.
- **Painel de conversas (`ChatDock`):** lista de contatos de um lado, conversa do outro, aberto pelo balão da barra de título em qualquer tela. "Chamar para a sala" manda o código `ARCA-` no texto; do outro lado **só esse formato** vira um botão "Entrar na sala" (confirma antes se a pessoa já está noutra sala).
- **Pedido de amizade tem identidade (`Peer::FriendRequest { id }`, `Store::admits_request`):** o app de quem pediu redisca sozinho a cada poucos segundos, então "recusado" não pode ser só uma lista de ignorados (era assim, e pedir de novo nunca mais aparecia). Agora `Contact.request` muda cada vez que a pessoa é adicionada; o mesmo `id` recusado fica quieto, um `id` novo volta a avisar. Depois de `MAX_REFUSALS` (3) recusas não avisa mais. Quem foi removido dos contatos também só volta com pedido novo.
- **Remover contato** corta a conexão na hora, apaga a conversa e põe em `ignored` (não volta como pedido).
- **Offline** = aparecer desconectado: também não anuncia a sala. Ausente automático (`auto_away_min`, padrão 10) não vale dentro de sala.

**Interface:** `Settings.tsx` tem navegação lateral (`PAGES`); assunto novo = página nova, sem empilhar na lista. Aviso "ao vivo" configurável em `Store.overlay` (6 posições, 4 aparências, transparência); pedido de entrada aparece mesmo com o aviso desligado. O aviso de 720p/480p some em 6 s e não repete antes de 5 min: o dono do projeto vetou aviso fixo sobre a imagem. Excluir contato sempre confirma (`ConfirmModal`). O painel "Sua transmissão" tem três colunas com a mesma estrutura (rótulo, controle de 30 px, uma linha de explicação); coisa nova ali segue esse molde. Na lista da sala, as ações são ícones na própria linha (o dono vetou botão embaixo do nome). `select.input` usa seta própria: não volte para a do navegador, que cola na borda.

**Ambiente de teste num PC só:** `tools/scripts/ambiente-teste.ps1` abre 3 cópias do app compilado (Ana, Beto, Caio) com dados em `target/ambiente-teste`, sem tocar no app instalado (`-Fechar`, `-Zerar`).

**Testar o app de verdade sozinho:** abra `target/release/arcacast.exe` com `ARCA_PROFILE` e `WEBVIEW2_USER_DATA_FOLDER` próprios e `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=N`; dá para dirigir a tela e chamar os comandos pelo protocolo do DevTools. Apague os perfis de teste depois.

### O. v1.3.0 — Chat da sala, desenhos, pings e tema de Natal
Pedido do dono do projeto: desenhar e pingar sobre a transmissão (como no Google Meet), **temporário**, desligável por quem transmite e por cada pessoa, e um chat da sala que some quando a sala acaba. Ele também pediu para **mexer só no que é importante** na transmissão: a 1.2.0 está fluida e não pode piorar.

**Duas correções pequenas na transmissão (só elas):**
- **AV1/HEVC pedido numa placa sem esse encoder (`build_original` em `host.rs`):** antes, a falha descia o modo para `Compat`, e esse modo ficava salvo para a placa (`Store.encoder_modes`), em CBR, H.264 e sem 720p, para sempre. Agora tenta H.264 no modo normal antes de descer de modo. Quem já ficou preso em `Compat` por isso continua assim: o app não sabe distinguir esse caso de uma placa que trava de verdade.
- **Codecs anunciados (`probeSupportedCodecs` em `player.ts`):** pergunta com `hardwareAcceleration: 'prefer-hardware'`. Sem isso o WebView2 diz que decodifica AV1 mesmo sem placa para isso (decodifica na CPU), e a sala escolhia AV1 para um PC que engasgaria.

**Canal dos extras (`RoomExtra` em `arca-proto`, `room.rs`):**
- É um **segundo stream QUIC** na conexão da sala (`ALPN_ROOM`), aberto pelo participante depois de entrar, começando com `RoomExtra::Hello`. Nenhuma mensagem nova em `RoomMsg` e `PROTOCOL_VERSION` continua 5: a 1.2.0 entra na sala normalmente. Anfitrião antigo nunca aceita o stream; o participante espera 8 s e marca os extras como indisponíveis (a UI diz que quem criou a sala precisa atualizar). Participante antigo nunca abre o stream e fica fora da lista `Capable` (a UI mostra "Fulano usa uma versão sem chat").
- Mensagem desconhecida no canal é **pulada**, não derruba a conexão (`read_extra` devolve `None`). Variante nova de `RoomExtra` vai no fim, e o teste `room_extra_roundtrip_and_fixed_order` trava a ordem.
- **O anfitrião é quem confere tudo:** preenche autor, nome e cor (ninguém escreve em nome de outro), aplica `clean_text` e limites por pessoa (`ExtraGates`: chat 15 seguidas/2 por s, traços 80/40, pings 4/1,5), descarta desenho numa transmissão que não está no ar ou com desenhos desligados, e aceita `MarksAllowed` só sobre a tela do próprio remetente.
- O histórico (até `ROOM_CHAT_HISTORY` = 50) fica **na memória do anfitrião** enquanto a sala existe e vai para quem entra. Nada em disco nem no log (invariante 10). O app guarda até 100 mensagens na memória e apaga ao sair da sala.
- **Link não é clicável:** o texto pode ser selecionado e há um botão "Copiar link" (regra de segurança do chat da seção N). Não troque por link que abre o navegador sem rever isso.

**Desenhos e pings:**
- Coordenadas de 0 a 65535 relativas ao **quadro de vídeo** (`MARK_SCALE`). Assim saem no lugar certo em qualquer tamanho de bloco, na janela PiP e na tela de quem transmite. Na sala, o vídeo usa `object-fit: contain`, e `MarkLayer` calcula a área real da imagem, sem as faixas pretas.
- O traço vai em pedaços de até 64 pontos a cada ~40 ms. Fica inteiro 2,6 s depois do último ponto e some em 0,9 s; o ping dura 2,8 s com o nome de quem pingou (`markScene.ts`). O `requestAnimationFrame` só roda enquanto há algo na tela.
- **Quem transmite desliga** pelo ícone de lápis riscado no bloco "Sua tela" (`Store.marks_allowed`, anunciado em `start_host` e quando o canal fica pronto). **Cada pessoa esconde** em Ajustes > Assistir (`localStorage` `arca.marks.show`); desligado, ela também não desenha.
- Ping de outra pessoa toca um som curto (`sfx.ping`, no máximo um a cada 1,2 s). Mensagem no chat fechado toca `sfx.message`.

**Janela de desenhos sobre a tela de quem transmite (`marks.rs`, `views/MarksOverlay.tsx`):** transparente, sem cliques, `WS_EX_NOACTIVATE` (não rouba o foco de um jogo), sempre no topo e **fora da captura** (`WDA_EXCLUDEFROMCAPTURE`): quem assiste vê o desenho pelo próprio app, não gravado no vídeo. Cobre o monitor inteiro (`rcMonitor`) ou a moldura da janela (`DWMWA_EXTENDED_FRAME_BOUNDS`), as mesmas áreas que o WGC captura. Só é criada no primeiro desenho, só aparece por 6 s depois do último e só com o alvo em primeiro plano. É destruída 90 s sem desenho ou quando a transmissão para. O motivo é não deixar uma janela por cima de jogo em tela cheia o tempo todo, o que pode tirar o jogo do modo de apresentação direto. Câmera não tem janela (o desenho aparece só na prévia). `recent_marks` entrega os últimos 4 s para a janela que acabou de abrir.
- ⚠️ **Nunca crie janela de dentro de um comando síncrono** (`#[tauri::command] fn` sem `async` roda na thread principal): no Windows o `build()` espera a própria thread principal e o app congela para sempre ("Não está respondendo", sem nada no log). Aconteceu no primeiro teste real, quando quem transmitia desenhou na própria prévia. Por isso `marks::incoming` cria a janela numa tarefa à parte e os comandos de chat e desenho são `async`.

**Tema de Natal (TEMPORÁRIO, só nesta versão):** pedido do dono do projeto para dezembro; a versão seguinte volta ao visual normal.
- Tudo fica em `seasonal.ts` (chave `XMAS_ENABLED` e período de 1º/dez a 6/jan), `components/Christmas.tsx` (abertura, neve, varal, trenó, biscoito), `xmasSfx.ts` (sons) e `xmas.css` (enfeites, todos sob `html.xmas`). Nas outras telas só há linhas marcadas com o comentário `TEMA DE NATAL` (main.tsx, App.tsx, Hub.tsx, TitleBar.tsx, Settings.tsx). `sfx.ts` ganhou `audioOut()`, genérico, que pode ficar.
- **Para tirar:** apague os quatro arquivos e as linhas marcadas. Para só desligar: `XMAS_ENABLED = false`. Mesmo sem mexer, some sozinho depois de 6 de janeiro, e cada pessoa desliga em Ajustes > Aplicativo (`localStorage` `arca.xmas`).
- **Abertura natalina** (`ChristmasSplash`) com os mesmos tempos da normal (`BOOT_REVEAL_MS`/`BOOT_TOTAL_MS`, ~3,3 s): neve, gorro caindo no "A", o ponto laranja descendo num fio como bola de Natal, varal de luzinhas acendendo e a mesma íris. A `BootSplash` normal não foi alterada.
- **Varal da barra de título (`TitleLights`):** desenhado na largura da área de arrastar (preso por um prego em cada ponta, nunca cortado) e com as lâmpadas piscando em três grupos alternados. O dono do projeto pediu piscar visível, não só um brilho leve.
- **Gorro dos avatares:** aba branca na largura do avatar cobrindo a borda de cima, como vestido; o dono achou o primeiro (pequeno e solto acima) desconexo.
- **Trenó com renas:** passa pelo alto do Hub (primeira vez 8 s depois de abrir, depois a cada 1,5 a 2,5 min, nunca com a janela escondida) e uma vez na abertura. Só existe na tela durante o voo.
- **Biscoito de gengibre** no rodapé do Hub: acena, e clicado leva uma mordida e toca o começo de "Jingle Bells" (domínio público); depois de três mordidas aparece outro.
- **Sons (`xmasSfx.ts`):** sininhos de trenó (ruído filtrado) e sinos sintetizados substituem os sons de evento com o tema ligado (o de erro continua o normal) e um "plim" toca quando a bola pousa na abertura. Volume e "sem som" dos Ajustes valem.
- **No app:** luzinhas na área de arrastar da barra de título (não cobrem nada), gorro no "A" da barra, gorros nos avatares maiores (cartão do perfil, contatos, lista da sala, lobby, pedidos), azevinho no cartão "Transmitir tela" e "Boas festas!" no rodapé do Hub. Neve só no Hub, atrás do conteúdo: nunca por cima do vídeo nem na sala.
- Só `transform`/`opacity` animados; com "Efeitos de animação" do Windows desligados não há neve nem luz piscando. As janelas transparentes (aviso ao vivo e desenhos) nunca recebem a classe.

**Testado:** `cargo test --workspace` (inclui chat e desenhos repassados, autor falsificado, caractere de inversão removido, desenho bloqueado e participante novo com anfitrião antigo) e duas cópias do app de desenvolvimento numa sala real, pelas DevTools: chat nos dois sentidos, histórico ao voltar, desenho e ping chegando com nome e cor, janela de desenhos na posição exata da janela transmitida, excluída da captura e sumindo sozinha, bloqueio por quem transmite e nada de conteúdo no log. **Não testado:** com pessoas de verdade em PCs diferentes, por cima de jogo em tela cheia, e com escala de DPI diferente de 100 %.

---

## 3. Invariantes para Modificações Futuras (NÃO QUEBRAR)
1. **Nunca faça `Map(D3D11_MAP_READ)` de texturas full-res dentro da thread `arca-video`.** Use o bitstream já codificado para prévias ou o `Downscaler` em GPU (`480×270`) fora do caminho crítico.
2. **Nunca envie vídeo contínuo quando `!arca_net::is_direct(&conn)` após `HOLEPUNCH_GRACE`.** Os relays públicos da n0 servem só para sinalização/controle e *hole punching*.
3. **Mantenha a compatibilidade do `store.json` (`#[serde(default)]`)** em `%APPDATA%\ArcaCast\store.json` para não apagar contatos.
4. **Confira permissões Tauri v2 em `apps/desktop/src-tauri/capabilities/default.json`** ao usar `@tauri-apps/api/window` no frontend (ex.: `allow-outer-position` para PiP). Janelas novas criadas pelo frontend precisam de rótulo coberto em `windows` (hoje `main`, `overlay`, `marks`, `pip-*`).
5. **Protocolo (`crates/arca-proto`) usa `postcard`, que codifica o índice da variante:** variante nova de enum vai sempre no **fim**, e qualquer mudança no fio exige **incrementar `PROTOCOL_VERSION`**. Única exceção aceita: variante nova no fim que só é enviada quando o outro lado optou pelo recurso (ex.: `PasswordRequired` só em sala com senha; `Peer::Chat` só para quem anuncia `PRESENCE_VERSION` ≥ 6); nunca mude campos de structs existentes (`RoomSnapshot`, `Control::Hello`...), isso sempre exige subir a versão.
6. **Quem espera keyframe precisa pedir um.** Todo caminho que põe um espectador em `resync` deve resultar em `keyframe_needed` (o cooldown protege contra tempestade).
7. **Não leia/grave código-fonte com `Get-Content`/`Set-Content` do PowerShell 5.1:** eles corrompem UTF-8 (acentos). Use as ferramentas de edição ou `bash`/`node`.
8. **Não remova o watchdog do encoder** (`Layer::stalled` / recriação em `run_pipeline`). Encoder de hardware travado em silêncio era a causa do "0 fps com a tela mexendo". Erro do encoder na thread `arca-video` não pode derrubar a transmissão: recria a camada.
9. **Versão em três lugares, sempre iguais:** `Cargo.toml` (workspace), `apps/desktop/package.json` e `apps/desktop/src-tauri/tauri.conf.json`. O updater compara a do `tauri.conf.json` com a tag do release.
10. **Nada de conteúdo pessoal no log:** ele vai para o "Copiar diagnóstico" que os amigos colam no Discord. Não registre título de janela, código `ARCA-`, conteúdo de chat ou caminhos do usuário.

---

## 4. Comandos de Verificação
```powershell
cargo build --workspace          # compila tudo
cargo test --workspace           # testes Rust
cd apps/desktop; npx tsc --noEmit # checa o TypeScript
cd apps/desktop; npx tauri build  # instalador NSIS em target/release/bundle/nsis/ (precisa da chave de assinatura; ver RELEASE.local.md)
```
- UI sem backend (dados fictícios de `src/mock.ts`): `npm --prefix apps/desktop run dev` → http://localhost:1420.
- Vários perfis na mesma máquina: variável `ARCA_PROFILE` (cada perfil tem identidade e `store.json` próprios).
