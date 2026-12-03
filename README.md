# Choral Chambers

**Escolha em qual saída de áudio cada aplicativo toca: arraste o app até a saída e pronto.**

*Per-app audio routing for Windows and Linux: drag each app to one of up to four outputs. UI in Portuguese.*

![Choral Chambers: fontes à esquerda e três saídas com apps](docs/demo.png)

Spotify nas caixas, Discord no fone, o jogo no monitor HDMI: cada app que está
tocando som vira uma caixinha que você arrasta para uma das até **quatro
saídas**, cada uma com o seu dispositivo e o seu volume. O Choral Chambers
lembra das escolhas, então quando o app reabre ele volta sozinho para a saída
dele.

Feito em Rust, com a interface em [Rune](https://github.com/anomalyco/rune).

## Recursos

- **Arrastar e soltar:** solte um app numa saída para mandar o som dele para lá.
  Solte de volta em *Fontes* para devolvê-lo à saída padrão do sistema.
- **Até 4 saídas**, cada uma ligada a um dispositivo. Duas saídas nunca usam o
  mesmo dispositivo.
- **Um app em várias saídas (eco):** arraste com **Ctrl** para o app tocar
  também em outra saída. O jogo no monitor e no fone, a música nas caixas e no
  headset. A cópia aparece com a marca *eco* e segue o volume da saída dela.
- **Volume por saída:** o slider ajusta todos os apps daquela saída, sem mexer
  no volume do dispositivo nem nos apps de fora dela.
- **Equalizador e atraso por saída:** 5 bandas (80 Hz a 10 kHz, ±12 dB) e um
  atraso de até 500 ms. O atraso alinha saídas fora de sincronia, como um
  headset Bluetooth que chega depois das caixas.
- **Memória:** saídas, volumes e quais apps vão para cada uma são salvos e
  reaplicados quando o app volta a tocar.
- **Menu de clique direito** em cada app, que liga e desliga cada saída
  ("Saída II · Monitor (HDMI) · eco"), para quem prefere não arrastar.
- **Windows e Linux** com o mesmo comportamento.

![Arrastando o Firefox para a Saída II](docs/dragging.png)

![Ctrl + arrastar: o Spotify ganha um eco na Saída I](docs/echoing.png)

![Equalizador e atraso da Saída I abertos](docs/tuning.png)

## Download

Baixe a versão mais recente em
[**Releases**](https://github.com/SamHavocH/choral-chambers/releases):

| Arquivo | O que é |
|---|---|
| `choral-chambers.exe` | O app (Windows 10 21H2+ ou Windows 11, 64 bits). Não precisa instalar: é só abrir. |
| `chambers.exe` | A ferramenta de linha de comando (veja [CLI](#cli)). |
| `Choral_Chambers-<versão>-x86_64.AppImage` | O app para Linux (x86-64, glibc 2.35+: Ubuntu 22.04, Debian 12, Fedora 36 ou mais novos). |

O executável não é assinado, então o Windows SmartScreen pode avisar na primeira
vez. Para abrir, clique em *Mais informações* e depois em *Executar assim mesmo*.

No Linux, torne o AppImage executável e abra:

```sh
chmod +x Choral_Chambers-*-x86_64.AppImage
./Choral_Chambers-*-x86_64.AppImage
```

O AppImage usa o PipeWire, o Wayland/X11 e o driver de vídeo do próprio sistema.
Se a sua distribuição não tiver FUSE, rode com `--appimage-extract-and-run`.

> **v0.1.0 é a primeira versão.** O roteamento foi testado no Linux (PipeWire),
> mas no Windows ainda não foi testado em máquina real; só compila. Se algo
> falhar, [abra uma issue](https://github.com/SamHavocH/choral-chambers/issues)
> com a versão do Windows e a mensagem de erro.

## Requisitos

- **Windows:** Windows 10 versão 21H2 ou mais nova, ou Windows 11.
- **Linux:** PipeWire com WirePlumber (o padrão nas distribuições atuais), em
  Wayland ou X11.
- **macOS:** não suportado.

## Como usar

1. Abra o Choral Chambers com algum app tocando som. Ele aparece em **Fontes**.
2. Na **Saída I**, escolha o dispositivo no menu (por exemplo, *Fone USB*).
3. Arraste o app de *Fontes* para a *Saída I*. O som dele passa a sair ali.
4. Clique em **Nova saída** para criar mais saídas, até quatro.
5. Use o slider de cada saída para ajustar o volume de todos os apps dela.
6. Para o app tocar em mais de uma saída, segure **Ctrl** enquanto arrasta ele
   para a outra saída (ou marque a saída no clique direito). Ele continua onde
   estava e ganha um *eco* na nova saída.
7. Para devolver um app ao normal, arraste-o de volta para *Fontes* ou use
   *Tirar de todas as saídas* no clique direito.

Cada app tem uma saída **principal** (a primeira onde você o colocou), e as
outras são **ecos**. Arrastar um eco para *Fontes* tira só aquele eco. Se você
tirar a saída principal, o primeiro eco vira a principal.

Remover uma saída (o **×** no canto) tira os apps dela; um app que só tocava
ali volta à saída padrão.

### Equalizador e atraso

Clique em **Equalizador e atraso**, logo abaixo do volume de uma saída, para
abrir o painel dela:

- **5 bandas** (80 Hz, 250 Hz, 1 kHz, 4 kHz e 10 kHz), de −12 a +12 dB, em passos
  de 0,5 dB. As pontas são *shelves* (graves e agudos), e as do meio são picos.
- **Atraso** de 0 a 500 ms, em passos de 1 ms. As setas do teclado ajustam de
  1 em 1 com o slider focado.
- **Zerar** volta ao som original.

Quando algo está ativo, a linha mostra o resumo em dourado ("EQ · atraso
120 ms").

**Para sincronizar duas saídas** (o mesmo app no monitor e num headset
Bluetooth, por exemplo), descubra qual delas toca **antes** e aumente o atraso
*dela* até as duas soarem juntas. O Bluetooth costuma chegar 150 a 300 ms depois.

No **Windows**, o equalizador e o atraso valem só para os **ecos** daquela
saída: colocar processamento no caminho do próprio app exigiria um driver de
áudio virtual. Para sincronizar no Windows, faça da saída mais lenta a
principal e deixe a mais rápida como eco, com o atraso nela.

Se o dispositivo de uma saída for desconectado (um fone Bluetooth, por
exemplo), a saída mostra *Dispositivo desconectado*. Os apps dela voltam ao
dispositivo assim que ele reaparece.

### Preferências

Ficam salvas em:

- Windows: `%APPDATA%\choral-chambers\settings.json`
- Linux: `~/.config/choral-chambers/settings.json`

Apagar o arquivo faz o app começar do zero.

### Desfazer tudo no Windows

O próprio Windows guarda a saída escolhida para cada app, e ela continua valendo
mesmo com o Choral Chambers fechado. Para desfazer:

- tire o app da saída no Choral Chambers (arrastando de volta para *Fontes*), ou
- vá em **Configurações → Sistema → Som → Mixer de volume** e clique em
  **Redefinir** para voltar todos os apps ao padrão.

## Como funciona

O modelo é o mesmo nos dois sistemas:

- uma **fonte** é um app tocando áudio, agrupado pelo executável;
- uma **saída** é um dispositivo físico, e rotear manda todos os fluxos do app
  para ele;
- o **volume da saída** é um ganho aplicado em cada app dentro dela;
- um **eco** é uma cópia do som do app tocando em outro dispositivo, com o
  ganho da saída do eco.

| | Windows | Linux (PipeWire) |
|---|---|---|
| Listar apps | `IAudioSessionManager2` | registry, nós `Stream/Output/Audio` |
| Listar saídas | `IMMDeviceEnumerator` | registry, nós `Audio/Sink` |
| Rotear | `IAudioPolicyConfig` (API não documentada, a mesma de *Volume do app e preferências de dispositivo*) | metadata `target.object` (o que `pactl move-sink-input` faz) |
| Volume | `ISimpleAudioVolume` em cada sessão | `Props:volume` do nó do fluxo |
| Eco | captura de loopback do processo (WASAPI), tocada no outro dispositivo com ganho próprio | um `libpipewire-module-loopback` por fluxo, que captura o fluxo do app e toca no outro dispositivo; o ganho é o `Props:volume` do nó de reprodução |
| EQ e atraso | biquads e linha de atraso em Rust (`chambers-audio/src/dsp.rs`) dentro da thread do eco | um `libpipewire-module-filter-chain` por saída: um sink virtual `choral-chambers.lane.<n>` com os biquads e o `delay` embutidos do PipeWire, que toca no dispositivo; apps e ecos da saída vão para ele, e os sliders mudam os controles ao vivo |

No Linux, o volume da saída usa `Props:volume`, que se multiplica com o volume
por canal do pavucontrol em vez de brigar com ele. Os ecos e o equalizador
rodam dentro do Choral Chambers: fechando o app, eles param. Os apps de uma
saída com equalizador voltam ao dispositivo padrão até o Choral Chambers abrir
de novo.

### Limitações conhecidas

- **Windows:** o roteamento por app usa uma API não documentada que a Microsoft
  pode mudar. Se não estiver disponível, o app avisa "per-app routing is not
  available on this Windows build".
- **Alguns apps só trocam de dispositivo quando reiniciam o áudio**, como certos
  jogos. Navegadores, Discord e Spotify costumam trocar na hora.
- **Só reprodução:** microfones e entradas não entram.
- **Ecos, equalizador e atraso param quando o Choral Chambers fecha**, porque
  são feitos por ele.
- **Equalizador e atraso no Windows** valem só para os ecos (veja
  [Equalizador e atraso](#equalizador-e-atraso)). Não há compensação automática
  de volume: um reforço grande em várias bandas pode saturar, então prefira
  cortar o que sobra a reforçar o que falta.
- **Ecos no Windows** precisam do Windows 10 2004 ou mais novo, ainda não foram
  testados em máquina real e têm uma pequena latência (até ~100 ms) em relação à
  saída principal. A captura pega a árvore de processos do app; se o volume da
  saída principal afetar o eco, ajuste o slider do eco.
- **Volume só por saída**, não por app (decisão de projeto).
- A interface está em português.

## CLI

O `chambers` faz o mesmo roteamento pelo terminal, útil para testar ou para
scripts. Apps e saídas podem ser dados pelo número da lista ou por um trecho do
nome.

```sh
chambers list                  # saídas e apps tocando
chambers route spotify hdmi    # manda o Spotify para a saída cujo nome contém "hdmi"
chambers route 0 2             # pelo número da lista
chambers gain spotify 40       # ganho do app em 40%
chambers reset spotify         # devolve à saída padrão
chambers mirror spotify fone --percent 60   # eco: também toca no fone, a 60%, enquanto o comando roda
chambers dsp spotify caixas --eq 3,0,-2,0,4 --delay 120   # EQ (5 bandas em dB) e atraso, enquanto o comando roda
```

## Compilar

Precisa do Rust estável recente (edição 2024), instalado via
[rustup](https://rustup.rs).

```sh
git clone https://github.com/SamHavocH/choral-chambers
cd choral-chambers
cargo run --release -p choral-chambers    # o app
cargo run --release -p chambers-cli -- list
```

### Linux

Instale os cabeçalhos do PipeWire, o clang (usado pelo bindgen) e as
bibliotecas de janela do Rune:

- Arch / CachyOS: `sudo pacman -S pipewire clang libxkbcommon wayland`
- Debian / Ubuntu: `sudo apt install libpipewire-0.3-dev libspa-0.2-dev libclang-dev libxkbcommon-dev libwayland-dev`
- Fedora: `sudo dnf install pipewire-devel clang-devel libxkbcommon-devel wayland-devel`

### Windows

Compila direto com o toolchain padrão do rustup (`x86_64-pc-windows-msvc`), que
pede as Build Tools do Visual Studio.

### Compilação cruzada para Windows a partir do Linux

```sh
rustup target add x86_64-pc-windows-gnu
sudo pacman -S mingw-w64-gcc        # ou o pacote mingw-w64 da sua distribuição
cargo build --release --target x86_64-pc-windows-gnu -p choral-chambers -p chambers-cli
# → target/x86_64-pc-windows-gnu/release/{choral-chambers,chambers}.exe
```

O `.exe` gerado não depende de DLLs do mingw.

### AppImage

```sh
packaging/appimage.sh
# → target/appimage/Choral_Chambers-<versão>-x86_64.AppImage
```

O script compila o app, monta o AppDir (binário, `.desktop`, metainfo AppStream e
ícone, de `packaging/`) e empacota com o `appimagetool`, que ele baixa sozinho.
Precisa do `rsvg-convert` (librsvg) para o ícone.

O AppImage só roda em sistemas com glibc igual ou mais nova que a usada para
linkar. Para que ele rode em distribuições mais antigas, o script linka contra a
glibc 2.35 usando o [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)
quando ele e o [Zig](https://ziglang.org) estão no `PATH`:

```sh
cargo install --locked cargo-zigbuild    # e o Zig: https://ziglang.org/download/
GLIBC=2.35 packaging/appimage.sh         # 2.35 é o padrão
```

Sem eles, o script usa o `cargo build` comum e avisa que o AppImage vai exigir a
glibc da máquina onde foi gerado.

O AppImage não embute PipeWire, Wayland, xkbcommon nem drivers de vídeo. O
PipeWire precisa falar o protocolo do serviço que está rodando, e os drivers são
do sistema.

### Ícone

O ícone nasce de `packaging/icon.svg`. Depois de editá-lo, rode
`packaging/icons.sh` (precisa de `rsvg-convert` e do Python com Pillow) para
regenerar:

- `packaging/choral-chambers.ico`, que o `build.rs` embute no `.exe` com os
  dados de versão. O app o usa na barra de título, na barra de tarefas e no
  Alt+Tab.
- `crates/choral-chambers/assets/icon-256.png`, o ícone da janela no Linux
  quando não há `.desktop` instalado (um AppImage sem integração, por exemplo).

Os dois ficam versionados, então um build comum não precisa dessas ferramentas.

### Release

```sh
packaging/release.sh
# → target/dist/<versão>/: os dois .exe, o AppImage e SHA256SUMS.txt
```

Gera todos os arquivos do release e remove dos binários o caminho da máquina
onde foram compilados (`--remap-path-prefix`).

## Desenvolvimento

```sh
cargo test --workspace
```

Os testes cobrem as regras (arrastar para uma saída, devolver às fontes, limite
de 4 saídas, dispositivos exclusivos, reaplicar regras quando um app reabre) e
um arraste de ponta a ponta no runtime headless do Rune.

O Rune renderiza a interface sem janela, com dados falsos, para conferir o
visual:

```sh
cargo run -p choral-chambers -- --snap demo.png --scene demo --settle --scale 2
```

As cenas disponíveis são `demo`, `dragging` e `empty`.

### Estrutura

```
crates/
  chambers-audio/    trait AudioBackend + backends PipeWire (Linux) e Core Audio (Windows)
  chambers-cli/      a CLI `chambers`
  choral-chambers/   o app
    src/model.rs     estado e regras (sem UI e sem áudio: testável)
    src/view.rs      a interface em Rune
    src/worker.rs    thread de áudio: aplica rotas e volumes, envia snapshots
    src/theme.rs     paleta, tipografia e formas
    src/demo.rs      dados falsos para cenas e testes
```

O Rune é pré-lançamento e está fixado numa revisão específica no `Cargo.toml`,
junto com os patches que ele exige.

## Roadmap

- Testar e ajustar o roteamento no Windows em máquinas reais.
- Ícone na bandeja e iniciar com o sistema.
- Medidor de nível em cada saída.
- Ecos que continuam com o Choral Chambers fechado (Linux: loopbacks no
  servidor do PipeWire).
- Atualizar a lista por eventos do sistema em vez de a cada segundo.

## Créditos

- Interface feita com [Rune](https://github.com/anomalyco/rune), da Anomaly.
- Fonte [Cormorant Garamond](https://github.com/CatharsisFonts/Cormorant), sob a
  SIL Open Font License 1.1 (`crates/choral-chambers/assets/fonts/OFL.txt`).
- O nome e o clima visual (pedra escura, latão e luz de vela) são uma homenagem
  às Choral Chambers de *Hollow Knight: Silksong*. Este é um projeto de fã, sem
  afiliação com a Team Cherry, e não usa nenhuma arte, logotipo ou outro
  material do jogo.

## Licença

[MIT](LICENSE).
