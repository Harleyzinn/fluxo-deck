# Fluxo Deck

Painel pessoal para Windows, feito em Rust (egui), pensado para ficar aberto no segundo monitor.
Preto e branco por padrão, com mais 7 temas; um único `.exe`, sem instalador.

## Recursos

- **Home**: cartões com relógio, sistema, clima, cotações, tarefas, mídia e mais; escolha quais aparecem e arraste para mudar a ordem em Config. Clique no título de um cartão para abrir a aba.
- **Busca rápida (Ctrl+K)**: abre abas e atalhos, faz contas (`12*3`), converte unidades (`10 km em milhas`) e moedas (`50 usd em brl`), inicia timers (`timer 10`), cria tarefas (`tarefa comprar pão`), anota (`nota ligar às 15h`), cria lembretes (`lembrar 15:30 ligar`, `lembrar 20 min bolo`), gera senhas (`senha 20`), lança gastos (`gasto 25,50 almoço`), cria QR codes (`qr https://...`), troca de tema (`tema roxo`), bloqueia o PC e agenda o desligamento (`desligar 30`).
- **Temas**: preto e branco, grafite, meia-noite, floresta, vinho, roxo, terminal âmbar e claro, com 9 opções de cor de destaque.
- **Modo relógio (F10)**: relógio na janela toda; pode abrir sozinho quando o PC fica parado.
- **Sistema**: CPU, memória, disco, rede, processos e temperaturas em tempo real, com aviso de disco ou memória quase cheios e botão para fechar programas.
- **Neural**: rede neural treinando ao vivo (mapa de decisão, pesos, curvas de perda).
- **Hardware** e **Periféricos**: GPU, bateria do notebook e de mouse/headset sem fio (quando o aparelho informa).
- **Mídia**: controla o que está tocando no Windows, com volume geral e por aplicativo.
- **Clima** (Open-Meteo) e **Cotações** (AwesomeAPI): moedas e cripto em reais, gráfico de 30 dias e conversor.
- **Agenda**: calendário, lembretes, importação de `.ics`, hábitos e contagem regressiva para datas.
- **Notícias**: manchetes de sites por RSS; ligue, desligue ou adicione fontes.
- **Uso do PC**: quanto tempo cada programa ficou em primeiro plano (hoje, 7 e 30 dias). Fica só no seu PC e pode ser pausado ou apagado. Aceita um limite diário por programa, com aviso.
- **Roblox**: jogadores online, visitas, favoritos, aprovação, picos diários e aviso de meta de jogadores dos jogos que você acompanha (dados públicos, sem login).
- **Gastos**: entradas e saídas do mês por categoria, lançamentos que se repetem todo mês, gráfico de 6 meses, comparação com o mês anterior, limite mensal opcional e exportação para planilha. Fica só no seu PC.
- **Disco**: mapa do que ocupa espaço, com WizTree se estiver instalado.
- **Ferramentas**: atalhos, histórico da área de transferência, latência, QR code (link, texto ou Wi-Fi) e teste de velocidade (servidores da Cloudflare, só quando você clica).
- **Foco**: cronômetro, temporizador e Pomodoro com notificação do Windows e histórico de 14 dias; lembrete opcional de pausa.
- **Notas**: tarefas e bloco de notas salvos automaticamente.
- **Config**: menu lateral do seu jeito, backup e restauração dos dados, iniciar com o Windows, escala da UI, janela (tela cheia em um monitor, sempre no topo), intervalo do monitor e atualizações.

> Capturas de tela: _em breve_ (`docs/screenshots/`).

## Instalar

1. Baixe `fluxo-deck-x86_64-pc-windows-msvc.exe` na [última release](https://github.com/Harleyzinn/fluxo-deck/releases/latest).
2. Salve em uma pasta onde você tem permissão de escrita (ex.: `%LOCALAPPDATA%\Fluxo Deck\`; **não** em `Program Files`, senão a atualização automática não consegue trocar o arquivo).
3. Execute. O Windows SmartScreen pode avisar, pois o executável não é assinado.

Os dados ficam em `%APPDATA%\deck\data\` (configurações, notas, `crash.log`).

## Atualização automática

- Ao abrir e a cada 6 h, o app consulta a API pública de releases do GitHub (no máximo uma requisição por vez, com ETag).
- Se houver versão estável mais nova, aparece um aviso com as notas: **Atualizar agora**, **Depois** ou **Ignorar esta versão**. Nada é instalado sem você clicar.
- O download é feito só por HTTPS (hosts do GitHub), conferido por SHA-256 (campo `digest` da API e/ou arquivo `.sha256` da release) e só então substitui o executável. Se algo falhar, o arquivo antigo é restaurado.
- Config > Atualizações: versão atual, última verificação, botão **Verificar agora** e a opção **Verificar automaticamente** (ligada por padrão).

## Compilar do código-fonte

Requer Rust (stable) e o MSVC Build Tools + Windows SDK (`rc.exe`, usado para embutir o ícone).

```powershell
cargo test
cargo build --release   # -> target\release\*.exe
```

Para publicar uma versão: atualize `version` no `Cargo.toml`, crie a tag `vX.Y.Z` e envie (`git tag v0.2.0; git push --tags`). O workflow `release` compila, gera o `.sha256` e cria a release.

## Licenças

Código sob [MIT](LICENSE). O Deck apenas **detecta** o WizTree instalado no seu computador e o chama quando você pede; ele **não** o distribui nem o baixa. O WizTree é gratuito só para uso pessoal e tem licença própria (<https://diskanalyzer.com>).
