# Fluxo Deck

Painel pessoal para Windows, feito em Rust (egui), pensado para ficar aberto no segundo monitor.
Visual 100% preto e branco, um único `.exe`, sem instalador.

## Recursos

- **Home**: cartões com relógio, sistema, clima, cotações, tarefas, mídia e mais; escolha quais aparecem em Config.
- **Busca rápida (Ctrl+K)**: abre abas e atalhos, faz contas (`12*3`), inicia timers (`timer 10`) e cria tarefas (`tarefa comprar pão`).
- **Modo relógio (F10)**: relógio na janela toda; pode abrir sozinho quando o PC fica parado.
- **Sistema**: CPU, memória, disco, rede, processos e temperaturas em tempo real.
- **Neural**: rede neural treinando ao vivo (mapa de decisão, pesos, curvas de perda).
- **Hardware** e **Periféricos**: GPU, bateria do notebook e de mouse/headset sem fio (quando o aparelho informa).
- **Mídia**: controla o que está tocando no Windows.
- **Clima** (Open-Meteo) e **Cotações** (AwesomeAPI): moedas e cripto em reais, gráfico de 30 dias e conversor.
- **Agenda**: calendário, lembretes, importação de `.ics` e hábitos.
- **Disco**: mapa do que ocupa espaço, com WizTree se estiver instalado.
- **Ferramentas**: atalhos, histórico da área de transferência e latência.
- **Foco**: cronômetro, temporizador e Pomodoro com notificação do Windows e histórico de 14 dias.
- **Notas**: tarefas e bloco de notas salvos automaticamente.
- **Config**: iniciar com o Windows, escala da UI, janela (tela cheia em um monitor, sempre no topo), intervalo do monitor e atualizações.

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
