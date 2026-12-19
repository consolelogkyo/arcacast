# Changelog & Registro de Engenharia — ArcaCast

Versão mais nova no topo. O porquê de cada decisão está em `CLAUDE.md` (raiz).

## v1.3.0 (2026-12-19) — Chat da sala, desenhos, pings e tema de Natal

### Sala
- **Chat da sala** na aba "Chat" da lateral (e no balão da barra da sala, com contagem de não lidas): só quem está na sala vê, fica na memória do anfitrião enquanto a sala existe (últimas 50 mensagens chegam para quem entra) e some quando ela fecha. Texto puro; link tem botão "Copiar link" e não abre sozinho.
- **Desenhar e pingar sobre a transmissão** (lápis e alvo na barra de cada tela): o traço some ~3,5 s depois de terminar e o ping mostra o nome de quem pingou por ~3 s. Aparece para todos na sala e, para quem transmite, numa janela transparente por cima da tela ou janela transmitida, fora da captura (não entra no vídeo).
- **Quem transmite desliga** os desenhos na própria tela (ícone de lápis riscado no bloco "Sua tela"); **cada pessoa esconde** em Ajustes > Assistir.
- Novo canal `RoomExtra` (2º stream na conexão da sala), conferido pelo anfitrião: autor, tamanho, ritmo e caracteres invisíveis. `PROTOCOL_VERSION` continua 5: quem está na 1.2.0 entra normalmente, só não vê chat nem desenhos.
- Barra de controles da tela quebra linha em vez de cortar quando o bloco é estreito (lado a lado).

### Tema de Natal (temporário, só nesta versão)
- Abertura natalina (mesmos ~3,3 s): neve, gorro no "A", bola de Natal no lugar do ponto laranja e varal de luzinhas.
- Luzinhas na barra de título, gorros nos avatares, azevinho no cartão "Transmitir tela", neve atrás do Hub e "Boas festas!" no rodapé. Sem neve na sala.
- Varal da barra de título sob medida (preso nas duas pontas) e piscando; gorros vestidos nos avatares.
- Trenó com renas passando pelo Hub de tempos em tempos e na abertura; biscoito de gengibre no rodapé que toca "Jingle Bells" ao ser clicado.
- Sons natalinos (sininhos e sinos sintetizados) no lugar dos sons de evento, e um "plim" na abertura.
- Desliga em Ajustes > Aplicativo e some sozinho depois de 6 de janeiro. Para remover do código: `seasonal.ts`.

### Correções de chat e desenhos
- **App de quem transmite congelava** ao desenhar na própria prévia: a janela de desenhos era criada de dentro de um comando que roda na thread principal. Agora é criada em segundo plano, e os comandos de chat e desenho rodam fora da thread principal.

### Transmissão
- **AV1/HEVC indisponível na placa** tenta H.264 no modo normal antes de cair para o modo compatível. Antes, o modo compatível (CBR, sem 720p) ficava salvo para a placa.
- **Codecs anunciados só com decodificação por hardware:** o WebView2 anunciava AV1 mesmo decodificando na CPU.

## v1.2.0 (2026-12-15) — Imagem lisa em rede ruim, mensagens, status e troca ao vivo

### Rede
- **"Sem caminho direto neste repassador" não encerra mais a entrada:** a ponte espera 6,5 s pelo caminho direto (antes recusava cedo demais), o host oferece até 3 pontes e não repete a que falhou por 45 s, e quem não consegue por uma ponte volta para o host e continua tentando. Ponte não recusa mais quem acabou de entrar na sala.
- **Explicação na tela:** "Abrindo caminho direto até Fulano…" com "Por que isso acontece?" em linguagem comum, e nova tentativa automática a cada 12 s.
- **Controle de congestionamento próprio** no lugar do CUBIC: perda de Wi-Fi e ping alto não derrubam mais a velocidade.
- **Relógio de reprodução:** a imagem ganha só o atraso que a conexão precisa (até 1,5 s) e para de tremer; o áudio acompanha sem cortes.
- **ABR pela fila de envio, não pelo ping:** mede a banda real, desce direto para o que cabe, age em até 1 s e a 480p também reduz (até 350 kbps). Quem só está longe continua na original.
- **Reconexão sem fechar a tela** quando a ponte sai ou o caminho cai.
- Simulação (`netsim`, na tela do espectador, depois dos 6 s iniciais): ping de 245 ms com 1 % de perda, 58 fps na original, 3,0 % do tempo parado, maior pausa 0,23 s; Wi-Fi ruim, 60 fps, 1,1 %; 3 Mbps, 30 fps, 3,6 %; 1,2 Mbps, 29 fps, 0,5 % (ao entrar ainda há uma pausa de até ~2 s); queda para 3 Mbps no meio, 58 fps, 3,7 %. Não testado entre PCs com internet ruim de verdade.

### Transmissão
- **Trocar janela, tela, câmera, qualidade ou áudio sem parar:** botão "Trocar tela" na sala e "Escolher apps" para ligar/desligar o som de cada programa. Medido entre duas cópias do app no mesmo PC: áudio não interrompe o vídeo (maior intervalo 42 ms); trocar de janela dá uma pausa de ~0,24 s.
- **Vigia da thread de vídeo:** se uma chamada do driver não voltar em 5 s, a transmissão recomeça sozinha.
- **"Fulano entrou na sala" aparece uma vez só** (o evento era enviado duas vezes à janela principal, e de novo quando a pessoa começava a assistir).
- **Quem assiste não congela** quando só o áudio do host muda.

### Social
- **Status** Online, Ausente, Ocupado e Offline (aparecer desconectado), com ausente automático.
- **Adicionar alguém da sala** pelo ícone ao lado do nome.
- **Painel de conversas** no balão da barra de título, em qualquer tela: todos os contatos com status, última mensagem e não lidas de um lado, a conversa do outro. "Chamar para a sala" manda um convite que vira botão "Entrar na sala".
- **Pedido de amizade recusado pode ser refeito:** antes a pessoa ia para uma lista de ignorados para sempre e um pedido novo nunca mais aparecia. Agora cada pedido tem identificação: o recusado não volta sozinho, um novo volta (até 3 recusas). Botão "Pedir amizade de novo" nos pedidos sem resposta.
- **Mensagens entre contatos:** direto entre os dois PCs, criptografadas, só na memória, texto puro, com limite de tamanho e de frequência.
- **Apelido do contato fica salvo** depois da primeira conexão: antes, quem foi adicionado sem apelido aparecia como "Contato 1a2b3c" sempre que estava offline.
- **Confirmação ao remover contato.** Remover corta a ligação na hora e apaga a conversa.
- `PRESENCE_VERSION = 6`; protocolo de mídia e sala continua v5 (compatível com a 1.1.x, que não vê status nem mensagens).

### Interface
- **Ajustes refeitos** com páginas: Perfil e status, Aviso ao vivo, Assistir, Sons, Aplicativo, Ajuda e Sobre.
- **Painel "Sua transmissão"** refeito: Modo, Qualidade e Áudio em três colunas iguais.
- **Na sala,** adicionar, conversar e remover são ícones na linha da pessoa.
- **Menu de status** não abre mais por trás do cartão "Transmitir tela"; seletores com a seta afastada da borda; Ajustes maior, acompanhando a janela.
- **Aviso "ao vivo" personalizável:** 6 posições, 4 aparências, transparência e avisos de quem entrou.
- **Aviso de 720p/480p** pequeno, some em 6 s, não repete antes de 5 min e pode ser desligado.

## v1.1.1 (2026-12-02) — Redimensionar sem queda, ABR sem rebaixar à toa e aviso da câmera

### Transmissão que não trava ao redimensionar a janela
- **"Parâmetro incorreto (0x80070057)" ao aumentar a janela:** no quadro em que a janela transmitida cresce (ex.: vídeo do navegador entrando em tela cheia, 1920×1032 → 1920×1080), o WGC já informa o tamanho novo, mas a textura ainda é a do pool antigo. O conversor lia fora dela, a GPU recusava e a transmissão caía e era recriada (vídeo parado 2–10 s, às vezes seguido de travamento do encoder). Agora o tamanho usado é limitado ao da textura (`wgc.rs`). Medido com uma janela de teste mudando de tamanho a cada 3 s por 40 s: antes 1 erro a cada aumento, agora nenhum, ~57 fps estáveis.
- **Espera entre tentativas volta a 2 s:** a contagem de falhas do `video_thread` só zerava ao trocar a fonte. Depois de 4 quedas espaçadas (horas de live), cada nova queda deixava o vídeo parado 10 s. Agora zera se a transmissão rodou 30 s sem erro.
- O erro de conversão diz o tamanho (`conversão WxH`) no log.

### ABR sem rebaixar à toa
- **Espera pelo keyframe não conta mais como perda:** ao entrar ou trocar de camada, o host pula quadros até o próximo keyframe, e cada quadro pulado contava como descarte. A 60 fps, 50 ms de espera já davam os 3 descartes que o ABR lê como rede ruim. Por isso, mesmo com rede boa, quem subia para a original era rebaixado 2 s depois, e quem ia para a 720p descia para a 480p 2 s depois, em cascata (visto no log de uma live real). Agora só contam os quadros pulados depois de perda de verdade: fila cheia ou pedido de keyframe do espectador (`ViewerSlot::resync_loss`).
- **Carência de 3 s no ABR** depois de entrar ou trocar de camada (`SETTLE_SECS`): o keyframe grande e a fila recomeçando também elevam RTT e atrasos por 1–2 s.
- **~1 s de tela preta ao entrar:** os quadros vão em streams QUIC paralelos e o quadro seguinte (pequeno) costumava chegar antes do keyframe (grande). O espectador achava que tinha perdido o keyframe, pedia outro, e o host pulava quadros até o próximo (intervalo mínimo de 1,2 s). Agora quadros que chegam antes do keyframe da camada esperam por ele (até 1 s, 30 quadros) e entram na fila de reordenação. Restos da camada anterior ainda em trânsito também não fazem mais o espectador "voltar" para ela. Medido no mesmo PC: descartes na entrada de 68 → 0, e o primeiro segundo passa de 0 para 60 fps.
- Sem mudança no fio (protocolo continua v5): as correções do host valem com espectadores na 1.1.0, e as do espectador com hosts na 1.1.0.

### Aviso claro quando a câmera não liga
- Antes, quem transmitia a webcam via só o texto do Windows (ex.: "a câmera parou de responder: Falha do Hardware MFT ao iniciar streaming devido à falta de recursos de hardware. (0xC00D3704)", visto num log real). Agora a faixa de aviso da prévia diz o que fazer:
  - **Câmera bloqueada na privacidade do Windows** (lido no registro, `ConsentStore\webcam`: geral, apps da área de trabalho ou política da máquina, ou `E_ACCESSDENIED`): explica onde liberar e mostra o botão **Abrir configurações da câmera** (`ms-settings:privacy-webcam`).
  - **Câmera ocupada** (`0xC00D3704` e câmera tomada por outro app): pede para fechar o outro app (Discord, Teams, navegador, app Câmera); a transmissão já tenta de novo sozinha.
  - O botão "Trocar janela" vira "Trocar fonte" nesses casos.
- `HostStatus.errorKind` (`camera_privacy` | `camera_busy`) para a interface não depender do texto do erro. Prévia sem backend: `?campriv` ou `?cambusy` na URL.
- `reads_camera_privacy_from_registry` não depende mais de a chave `ConsentStore\webcam` existir na máquina (lê o número do build do Windows para testar a leitura do registro).
- Entrada `1.1.1` em Novidades (`releaseNotes.ts`).

## v1.1.0 (2026-12-02) — Camada 720p e transmissão sem queda de fps

### Camada 720p no ABR
- **720p antes de 480p:** quando a conexão de um espectador não aguenta a original (ex.: 1080p), o ABR agora desce primeiro para uma camada **720p** (`LAYER_MEDIUM`, H.264, mesmo fps da original, ~45 % do bitrate alvo entre 2 e 4,5 Mbps). Só se continuar ruim na 720p por 2 s ele desce para a 480p. A volta é degrau por degrau (480p → 720p → original) a cada período limpo (30 s, depois 60, 120, 240 s nas próximas vezes que sair da original). Antes ia direto da original para 480p.
- **Opção 720p para quem assiste:** o seletor de qualidade do bloco de vídeo tem **Original / Intermediária · 720p / Econômica · 480p**, trocando ao vivo sem reconectar. O selo mostra `720p · AUTO` e o aviso diz para qual qualidade a tela foi.
- A 720p é codificada sob demanda (como a 480p) e só existe quando a original é maior que 720p e o encoder está no modo normal. Com qualidade 720p, ou com o encoder em modo compatível ou software (placas antigas), quem pede 720p recebe a original, e o ABR desce direto para 480p.
- O bitrate da 720p acompanha o da original ao vivo (~45 %, entre 2 e 4,5 Mbps, nunca acima de 3/4 dela): quando o ABR reduz a original por upload fraco, a 720p desce junto.
- Camadas sob demanda com falha ao criar o encoder tentam de novo a cada 5 s (antes tentavam a cada ciclo de ~5 ms, enchendo o log).
- Telemetria de quem transmite mostra `+720p` quando a camada está ativa, e o upload estimado inclui ela.
- **Selo com a qualidade recebida de verdade:** quando o host serve outra camada que não a pedida (720p sem a camada 720p, ou 720p/480p pedida a um repassador), ele avisa com `Control::LayerChanged { auto: false }`, no `Hello` e no `SetLayer` (mensagem que já existia, sem mudar o fio). O selo e o menu de qualidade mostram a camada recebida, e a opção 720p some quando a original já tem 720p ou menos.
- **Novidades 1.1.0** em `releaseNotes.ts` (o número de versão do app muda no lançamento).
- **Protocolo v5** (`PROTOCOL_VERSION` 4 → 5): uma v4 não sabe o que é a camada 2, então todos na sala precisam estar na versão nova.

### Transmissão não cai mais para ~26 fps
- **Encoder limitado pelo modo de baixa latência:** na AMD, ~20 s depois de começar, a transmissão caía de ~45 para ~26 fps (mesmo sem ninguém assistindo): no modo de baixa latência o encoder só aceita 1 quadro por vez e a placa baixa o clock dele (~27 ms por quadro). Agora, se por 3 s seguidos o encoder for o gargalo, ele é recriado sem baixa latência e passa a aceitar 3 quadros: medido 45 fps estáveis (a fonte inteira) por mais de 60 s, ~11 ms por quadro e atraso captura→chegada de ~22 ms (antes ~47 ms). A decisão fica lembrada por placa até fechar o app. NVIDIA/Intel começam como antes e só mudam se o mesmo gargalo aparecer.
- `EncoderConfig` ganhou `low_latency`; o log do encoder mostra "· baixa latência" quando ativo e registra a troca.

## v1.0.1 (2026-11-28) — Salas com senha e PCs mais antigos
- **Salas com senha:** ao criar a sala (agora abre uma janelinha com "Quem pode entrar" e a senha) ou ao transmitir, dá para definir uma senha. Quem entra digita a senha; quem acerta entra direto, sem pedir aceitação. 5 erros bloqueiam a pessoa por 10 minutos. O dono troca ou tira a senha na lateral da sala, e o cabeçalho mostra "COM SENHA". Numa sala com senha, a transmissão só aceita quem passou pela sala (o código de quem transmite não serve de atalho). Salas sem senha continuam abertas para quem ainda está na 1.0.0; nas com senha, a 1.0.0 não consegue entrar.
- **Novidades e versão:** canto inferior esquerdo da tela inicial com "Novidades" (o que mudou em cada versão, com uma bolinha até a pessoa ver a da versão atual) e "ArcaCast vX.Y.Z".
- **Logs em Ajustes:** seção própria com o caminho da pasta e o botão "Abrir pasta de logs".
- **Encoder que aprende com a placa:** antes de anunciar a transmissão, o ArcaCast testa se o encoder devolve o primeiro quadro. Se não devolver, ou se travar durante a live, ele sobe um degrau: normal → **compatível** (H.264 com bitrate constante e sem modo de baixa latência, que GPUs antigas como a RX 550 aceitam melhor) → **software** limitado a 720p30 (antes o software rodava em 1080p60, afogava processadores mais antigos e picotava o áudio). O modo que funcionou fica salvo por placa + versão do driver, então só acontece uma vez; atualizar o driver faz tentar o normal de novo.
- **Volta sozinho depois de erro:** se a captura ou o encoder falharem (driver de vídeo reiniciado, troca de GPU, janela que parou de gerar imagem), a transmissão tenta de novo sozinha em 2, 4, 8 s… em vez de ficar preta até alguém trocar a fonte.
- **Largura múltipla de 16:** janelas com tamanhos "tortos" (ex.: 1282 px) são codificadas em 1280 px; encoders antigos travavam ou corrompiam a imagem com isso.
- **Quem assiste:** um erro no decodificador não apaga mais a tela (ficava preta até o próximo quadro completo). O decodificador usa o perfil H.264 real do vídeo recebido, e se o da placa de vídeo falhar duas vezes em 15 s passa a decodificar no processador.
- **Log e diagnóstico:** o app agora grava log em `%APPDATA%\ArcaCast\logs` (antes, na versão instalada, os erros se perdiam). Em Ajustes, **Copiar diagnóstico** gera um relatório (versão, Windows, placas de vídeo e drivers, encoders, estado da transmissão, decodificação e o log recente) para colar no Discord, e **Abrir pasta de logs**. O log não guarda o título das janelas transmitidas.

## v1.0.0 (2026-11-28) — primeira versão no GitHub
- **Atualização automática pelo GitHub** (mesmo esquema da Babi): o app procura versão nova 6 s depois de abrir e a cada 4 h. Fora de uma sala, mostra a versão nova com contagem de 8 s e instala sozinho (ou "Depois"); dentro de uma sala nunca atualiza, só mostra o selo "ATUALIZAÇÃO x.y.z" na barra de título. Em Ajustes: "Procurar agora" e "Atualizar sozinho / Só avisar". O pacote só é instalado se a assinatura Ed25519 e o SHA-256 publicado no `latest.json` conferirem.
- **Instalador com a cara do ArcaCast:** imagens próprias (lateral e cabeçalho com o emblema, a malha P2P e o laranja do app), ícone do app, instalação por usuário (sem pedir administrador) e em português.
- **Botão "Parar minha tela":** ícone em preto, como o texto.
- Versão **1.0.0** (protocolo continua v4; conecta com 0.4.x e 0.5.x).

## v0.5.0 (2026-11-28)
- **Correção (prévia parada e 0 fps sem espectadores):** a camada original deixava de ser codificada quando o app achava que ninguém estava olhando (sem espectadores e sem a assinatura da prévia). A prévia congelava no primeiro quadro, a telemetria mostrava 0 fps / 0 Mbps mesmo com a tela mudando, e quem entrava esperava o encoder voltar. Agora a transmissão codifica sempre enquanto existe; com a tela parada o custo é quase zero, porque a captura só entrega quadro quando algo muda (até o mouse). A prévia também se reassina sozinha se parar de receber quadros, e um "parar prévia" atrasado de um bloco antigo não desliga mais a prévia nova (token por assinatura).
- **Repasse obrigatório:** a sala é uma árvore (cada espectador repassa a tela para até 2 amigos), então deixar cada um desligar o repasse jogava todo o upload em quem transmite. A opção "Ajudar a redistribuir" saiu da interface e o repasse é automático. Quem não serve de ponte fica de fora sozinho: espectador em 480p não recebe filhos e quem não tem caminho direto não vira candidato.
- **Correção (encoder travado):** o encoder de hardware às vezes parava de pedir quadros sem avisar (fila assíncrona do MFT travada ou `MEError` ignorado). A prévia congelava e a sala via 0 fps / 0 Mbps até reiniciar a transmissão. Agora o `HostSession` detecta o travamento (2,5 s sem aceitar ou devolver quadros) e recria o encoder na hora; se travar de novo em 90 s, troca para H.264 e depois para o encoder de software. `MEError` do MFT também dispara a recriação.
- **Webcam como transmissão:** nova aba **Câmera** em "Compartilhar tela". A câmera entra no mesmo pipeline da tela (Media Foundation Source Reader → textura BGRA → NV12 na GPU → encoder), na maior resolução até 1080p e no maior fps até 60. Conta como uma das 2 transmissões da sala.
- **Pedido de amizade:** **Adicionar amigo** envia um pedido; quem recebe vê **Pedidos de amizade** no Hub (ou um aviso fora dele) com **Aceitar / Recusar**. Ao aceitar, os dois passam a se ver. Quem enviou vê "Pedido enviado" e, com o outro online, "Pedido entregue · aguardando aceitar". Recusados não voltam a aparecer.
- **PiP por transmissão:** cada tela da sala ganha **Abrir em janela separada**: uma janela própria, sempre no topo, que pode ir para outro monitor (ex.: uma tela no monitor 1 e a outra no monitor 2). Fechar a janela devolve a tela para a sala.
- **PiP fácil de arrastar:** barra fina no topo ("Arraste para mover") e o vídeo inteiro arrasta a janela, tanto no PiP da sala quanto nas janelas separadas.
- **Áudio por app:** a lista mostra todos os apps com janela aberta, mesmo sem tocar nada (antes só apareciam os que estavam tocando). Ordem alfabética estável, e o WebView2 do próprio ArcaCast não aparece mais.
- **Botões:** ações de destaque secundário (Parar minha tela, Fechar tudo, Encerrar, "2 telas lado a lado") agora são brancas com texto preto (ícone vermelho nas de encerrar), no lugar do fundo translúcido com texto vermelho. O botão de participantes e o selo "SALA ABERTA" seguem como antes.
- **"Quem pode entrar"** na sala: opção encurtada para "Contatos entram, outros pedem".
- **Sons:** cliques em botões não fazem mais som; continuam os sons de sala, transmissão, pedidos e erros.
- **Sua tela na sala:** o bloco da sua transmissão mostra "AO VIVO · NINGUÉM ASSISTINDO AINDA" ou quantos estão assistindo.
- Protocolo continua **v4** (sem mudança no fio); 0.4.x e 0.5.x se conectam.

## v0.4.0 (2026-11-28)
- **Correção (tela preta após CGNAT):** espectador que só conseguia caminho UDP direto depois da janela de *hole punching* (3,2 s) voltava a receber vídeo, mas ninguém pedia keyframe, e a tela ficava preta até o próximo GOP (~3 s). Agora `send_video` pede keyframe sempre que descarta quadros de alguém em `resync`.
- **Rede ligada ao ping (RTT):**
  - Janela de reordenação do receptor passou de 35 ms fixos para `1,5 × RTT + 25 ms` (60–350 ms), segurando até 24 quadros. Menos congelamentos e pedidos de keyframe por quadros que só aguardavam retransmissão.
  - Prazo de envio por quadro: `max(450 ms, 3 × RTT)` até 900 ms.
  - Quadro mais antigo agora tem prioridade no envio (antes o mais novo furava a fila e o anterior chegava atrasado).
- **ABR por espectador:** quando só uma minoria da sala está com a conexão ruim, apenas esses espectadores vão para 480p automaticamente (aviso `480p · AUTO` + botão **Voltar para original**); o bitrate de todos só cai quando a maioria congestiona. Volta sozinho para a original após 30 s estáveis (com recuo progressivo até 240 s).
- **Nova animação de abertura (~3,3 s):** traço do logo, ponto que cai e pulsa, malha P2P com pacotes, letras em cascata, barra segmentada de status e íris revelando o Hub. A barra de título continua clicável durante a abertura, e a animação respeita "Efeitos de animação" desligados no Windows.
- **Protocolo v4** (nova mensagem `Control::LayerChanged`). Todos na sala precisam estar na 0.4.x.
- **Documentação:** `CLAUDE.md`, `README.md` e `docs/ARCHITECTURE.md` revisados e sincronizados com a versão; changelog em ordem.

## v0.3.2 (2026-11-27)
- **Prévia instantânea e fix AMD MFT:** desbloqueio `MF_TRANSFORM_ASYNC_UNLOCK` em hardware, `ICodecAPI` aplicado só antes de `SetOutputType`, cache de `last_idr`/`last_nv12` para janelas estáticas e fila `pendingChunks` no `VideoPlayer`. A prévia abre praticamente na hora (antes ~30–50 s; observado em teste local).
- **Modos simplificados de transmissão:** *Navegação/Leitura*, *Games* e *Filmes* + seletor de *Qualidade* (`720p`, `1080p`, `Nativa`) visível por padrão, com *Opções avançadas* para telemetria e ajustes finos.
- **Ícones e editor de avatar:** novos vetores para *Gato*, *Foguete* e *Planeta*; o seletor abre clicando na foto de perfil (ícone de lápis).
- **Áudio de UI:** clique tátil (`bandpass tap` + `sine thock` de 12 ms), volume padrão **50 %**.
- **Ordem dos monitores:** o principal aparece primeiro como `Monitor 1 · Principal`.
- **Animação de entrada** alongada para 2,45 s (substituída na v0.4.0).

## v0.3.1 (2026-11-27)
- **Instância única no Windows:** `single_instance.rs` com Mutex + Event (`CreateMutexW` / `CreateEventW`). Abrir o atalho de novo foca a janela existente em vez de criar processos e ícones duplicados na bandeja.
- **Escolha ao fechar (`×` / `Alt+F4`):** `CloseModal.tsx` e preferência `close_action` (`ask` | `tray` | `quit`) em `store.json` e Ajustes.
- **Sons de feedback (`sfx.ts`):** Web Audio API para cliques, criar/entrar/sair de sala, amigos entrando/saindo, início/fim de transmissão, pedidos e erros, com volume e mudo em Ajustes.
- **Ícones de perfil (`avatars.tsx`):** 12 ícones sincronizados via P2P junto à cor do perfil, sem backend.
- **Animações de UI:** abertura do app, pulso de radar ao conectar e entrada em salas.
- **Documentação:** `CLAUDE.md` na raiz com a arquitetura e o racional das mudanças.

## v0.3.0 (2026-11-27)
- **Salas em grupo estilo Discord (`ALPN_ROOM` + `Room.tsx`):** qualquer membro pode iniciar/parar transmissão sem derrubar a sala; **até 2 transmissões simultâneas** lado a lado ou em foco.
- **Prévia do host em 60 FPS:** o snapshot JPEG de 1 FPS na CPU (que causava *stall* `Map(READ)` na GPU) virou stream WebCodecs alimentado pelo `HwEncoder`, com opção de ocultar a prévia e pausa automática na bandeja.
- **Otimizações de hardware:**
  - Encode da camada `original` sob demanda (parado sem espectadores e sem prévia).
  - Miniaturas reduzidas na GPU (`ID3D11VideoProcessor` → `480×270`), copiando ~500 KB em vez de 8–33 MB.
  - Cache de 2,5 s para `ProcessTable` no medidor de sessões de áudio.
  - Janela `overlay` criada só durante transmissões, com cálculo físico de DPI.
  - Build release com `lto = "thin"`, `codegen-units = 1` e `strip = "symbols"`.
- **Rede P2P, CGNAT e banda:**
  - Bloqueio de vídeo pelos relays públicos da n0 + redirecionamento para participantes da sala como ponte P2P anti-CGNAT.
  - Cálculo correto de `relay_slots` livres na árvore de redistribuição.
  - Cooldown de keyframe (1,2 s) contra *Keyframe Storms*.
  - Envio concorrente com deadline (`SendStream::reset`) e recepção com janela de reordenação, sem Head-of-Line blocking.
  - Troca `ORIGINAL ↔ 480p` via `Control::SetLayer` sem reconectar, DTX de áudio e ABR AIMD.
- **Multi-GPU e áudio:** NVIDIA NVENC e Intel QuickSync + fallback H.264 por software + negociação de codec na sala + reconexão do `AudioPlayer` ao trocar a saída padrão + permissão `allow-outer-position` no PiP.

## v0.2.0
- Seletor de fonte sem rolagem lateral, com **miniaturas** de janelas e monitores.
- Layout revisado (botões cortados e elementos sem sentido corrigidos).
- **Feedback de transmissão:** indicador sutil `AO VIVO` sobre a janela transmitida (excluído da própria captura) e status em tempo real.
- **Controle de entrada estilo call:** aceitar/recusar pedidos, expulsar, políticas de entrada.
- **Qualidade ao vivo:** quem transmite muda a qualidade sem parar; quem assiste escolhe `ORIGINAL` ou `480p`.

## v0.1.0
- Primeira versão funcional: captura WGC + encode por hardware (Media Foundation), áudio por aplicativo (WASAPI Process Loopback) em Opus, P2P via `iroh` (QUIC) com árvore de redistribuição, UI Tauri + React com decodificação WebCodecs. Medições iniciais em `docs/M0-RESULTS.md`.
