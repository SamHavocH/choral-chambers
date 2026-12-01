# Ramal

Roteador de áudio por aplicativo: as fontes de áudio viram caixas que você
arrasta para até 4 saídas, cada uma com seu volume. UI em
[Rune](https://github.com/anomalyco/rune) (próxima etapa); este commit é o
**spike de roteamento** em linha de comando.

## Modelo (igual nos dois sistemas)

- **Fonte** = app tocando áudio, agrupado por executável/nome do app.
- **Saída** = um dispositivo físico. Rotear = mandar todos os fluxos do app pra ele.
- **Volume da saída** = ganho aplicado em cada app dentro dela (não no
  dispositivo, para não afetar apps fora da coluna).

| | Windows | Linux (PipeWire) |
|---|---|---|
| fontes | `IAudioSessionManager2` | registry, `Stream/Output/Audio` |
| saídas | `IMMDeviceEnumerator` | registry, `Audio/Sink` |
| rotear | `IAudioPolicyConfig` (não documentada) | metadata `target.object` |
| ganho | `ISimpleAudioVolume` | `Props:volume` do nó do fluxo |

## CLI

```sh
cargo run -p ramal-cli -- list
cargo run -p ramal-cli -- route spotify hdmi     # índice ou trecho do nome
cargo run -p ramal-cli -- gain spotify 40
cargo run -p ramal-cli -- reset spotify          # volta ao padrão do sistema
```

## Status

- **Linux:** testado no PipeWire 1.6.12 (list, route, gain, reset).
- **Windows:** compila (`cargo check --target x86_64-pc-windows-gnu`), ainda
  **não executado**. Para testar numa máquina Windows 10 21H2+/11 com Rust:
  `cargo run -p ramal-cli -- list`, depois `route` com um app tocando.
  O Windows grava a escolha por app; use `reset` para desfazer.
