# Choral Chambers

Roteador de áudio por aplicativo. Cada app tocando som vira uma caixa que você
arrasta para uma de até 4 saídas (fone, monitor, caixas…), cada uma com seu
volume. Feito em Rust com UI em [Rune](https://github.com/anomalyco/rune).

Visual: um salão de pedra à luz de vela, com carvão quente, latão e
pergaminho, painéis arqueados e serifa nos nomes. É uma inspiração sutil e
original, sem arte, logotipo ou ornamento do jogo.

## Rodar

```sh
cargo run -p choral-chambers                      # a janela, com o áudio real
cargo run -p choral-chambers -- --snap demo.png --scene demo --settle   # PNG headless com dados falsos
cargo test --workspace
```

Cenas headless: `demo`, `dragging`, `empty`.

Preferências (saídas, volumes e quais apps vão para cada saída) ficam em
`%APPDATA%\choral-chambers\settings.json` no Windows e em
`~/.config/choral-chambers/settings.json` no Linux. Quando um app reabre, ele
volta sozinho para a saída dele.

## Crates

- `chambers-audio`: backends de áudio atrás de uma trait comum.
- `chambers-cli`: a CLI `chambers` (`list`, `route`, `gain`, `reset`) para testar o roteamento.
- `choral-chambers`: o app (Rune). `model.rs` tem as regras, `view.rs` a UI,
  `worker.rs` a thread de áudio, `theme.rs` o visual e `demo.rs` os dados falsos.

## Modelo (igual nos dois sistemas)

- **Fonte** = app tocando áudio, agrupado por executável/nome do app.
- **Saída** = um dispositivo físico. Rotear = mandar todos os fluxos do app
  para ele. Duas saídas nunca usam o mesmo dispositivo.
- **Volume da saída** = ganho aplicado em cada app dentro dela (não no
  dispositivo, para não afetar apps fora da coluna).

| | Windows | Linux (PipeWire) |
|---|---|---|
| fontes | `IAudioSessionManager2` | registry, `Stream/Output/Audio` |
| saídas | `IMMDeviceEnumerator` | registry, `Audio/Sink` |
| rotear | `IAudioPolicyConfig` (não documentada) | metadata `target.object` |
| ganho | `ISimpleAudioVolume` | `Props:volume` do nó do fluxo |

## Status

- **Linux:** roteamento testado no PipeWire 1.6.12; UI testada headless
  (arrastar e soltar de ponta a ponta, limite de 4 saídas).
- **Windows:** `chambers-audio` compila para `x86_64-pc-windows-gnu`, mas ainda
  não foi executado. Para checar a UI inteira a partir do Linux, faltam os
  headers do mingw-w64 (`sudo pacman -S mingw-w64-gcc`); ou rode
  `cargo run -p choral-chambers` direto no Windows 10 21H2+/11.
  O Windows grava a saída escolhida por app; tirar o app da saída desfaz isso.

## Fonte

Cormorant Garamond, SIL Open Font License 1.1 (`crates/choral-chambers/assets/fonts/OFL.txt`).
