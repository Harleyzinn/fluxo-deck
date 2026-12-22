# Fluxo Deck

Painel pessoal para Windows, feito em Rust (egui), pensado para ficar aberto no segundo monitor.
Visual 100% preto e branco, um único `.exe`, sem instalador.

## Recursos

- **Home**: relógio, resumo do sistema, tarefas e mini visualizador da rede neural.
- **Sistema**: CPU, memória, disco, rede, processos e temperaturas em tempo real.
- **Neural**: rede neural treinando ao vivo (mapa de decisão, pesos, curvas de perda).
- **Foco**: cronômetro, temporizador e Pomodoro com notificação do Windows.
- **Notas**: tarefas e bloco de notas salvos automaticamente.
- **Config**: escala da UI, janela (tela cheia em um monitor, sempre no topo), intervalo do monitor e atualizações.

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
