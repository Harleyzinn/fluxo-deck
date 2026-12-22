# SPEC: "Deck", dashboard all-in-one para o segundo monitor (Rust)

Escrito pelo DIRETOR. O builder segue este documento; o dev senior (ponytail) revisa depois.

## Objetivo
App desktop Windows, escuro, glanceable, para ficar sempre aberto no segundo monitor. Baixo uso de CPU em idle, robusto (nunca dar panic por dado ruim), estado persistido.

## Stack (a confirmar com RESEARCH.md)
eframe/egui + egui_plot, sysinfo, serde/serde_json, chrono, directories, rand. Sem crate de ML: a rede neural e feita a mao.

## Layout
Barra lateral esquerda fina com abas (icones+texto): Home, Sistema, Neural, Foco, Notas, Config. Home = grade de cards com resumo de tudo (CPU/RAM/rede mini-graficos, relogio, proximo timer, tarefas abertas, mini-visualizador neural).

## Modulos
1. **Sistema**: CPU total + por nucleo (barras + historico 60s), RAM/swap, discos (uso por volume), rede (up/down com grafico), top 8 processos por CPU/RAM, uptime, temperaturas se existirem. Refresh 1s, historico em ring buffer.
2. **Relogio/Foco**: relogio grande, fusos configuraveis, pomodoro (25/5/15 configuravel) e timer/cronometro, aviso visual ao terminar.
3. **Notas/Tarefas**: lista de tarefas (adicionar, marcar, apagar, reordenar simples) e bloco de notas livre. Autosave em JSON; escrita atomica (tmp + rename); arquivo corrompido vira .bak e o app abre vazio, nunca crasha.
4. **Neural (destaque)**: MLP treinada ao vivo em thread propria.
   - Datasets 2D: XOR, circulo, duas luas, espiral, gaussianas; com ruido ajustavel e botao de gerar de novo.
   - Controles: camadas ocultas (0-5), neuronios (1-12), ativacao (tanh, relu, sigmoid, leaky relu), otimizador (SGD, momentum, Adam), learning rate, batch size, L2, play/pausa/passo/reset, velocidade (passos por frame).
   - Visualizacao: grafo da rede com arestas coloridas por sinal e espessura por |peso|, neuronios coloridos pela ativacao do ponto sob o mouse; mapa de decisao (textura) com pontos de treino/teste por cima; curvas de loss e acuracia (treino/teste); contadores de epoca, loss, acc.
   - Rede com f64 puro, pesos Xavier/He, backprop em lote, semente reproduzivel.
5. **Config**: tema/accent, escala de UI, monitor e posicao da janela, borderless, always-on-top, iniciar maximizado, intervalo de refresh.

## Requisitos nao funcionais
- Idle < 2% CPU quando nada anima (request_repaint_after com intervalo, nada de repaint continuo fora da aba Neural/Foco ativos).
- Sem `unwrap` em I/O ou dados externos. Erros viram toast/linha de status.
- Estado salvo em `%APPDATA%`/dirs do projeto; sobrevive a fechar e abrir.
- Release com `windows_subsystem = "windows"`, lto, strip.
- Codigo em modulos pequenos: `main.rs`, `app.rs`, `theme.rs`, `store.rs`, `tabs/{home,system,neural,focus,notes,settings}.rs`, `nn/{mod,net,data,train}.rs`.
- Testes unitarios no `nn/` (gradiente numerico bate com backprop, XOR converge, datasets deterministicos com semente) e no `store.rs` (round-trip, arquivo corrompido).

## Fora de escopo (v1)
Clima/noticias online, tray icon, auto-update, plugins.

## Criterio de pronto
`cargo build --release` sem warnings, `cargo test` verde, app abre, todas as abas funcionam, rede aprende XOR e espiral visivelmente, estado persiste.
