# Ambient

Нативна генеративна ембієнт-машина на Rust: дрон + ноти, FDN-реверберація,
пінг-понг дилей, 8-смуговий еквалайзер із живим спектром, таймер сну, запис у WAV.

Працює на Windows, macOS (Intel та Apple Silicon) і Linux.

## Завантаження

Готові збірки лежать на сторінці [Releases](../../releases):

| Система | Файл |
|---|---|
| Windows 10/11 | `ambient-windows.zip` (розпакуйте, запустіть `ambient.exe`) |
| macOS Intel | `ambient-macos-intel.zip` |
| macOS Apple Silicon (M1–M4) | `ambient-macos-arm64.zip` |
| Linux | `ambient-linux-x86_64.tar.gz` |

Збірки не підписані платним сертифікатом, тому під час першого запуску з'явиться попередження:

- **Windows:** SmartScreen -> «Докладніше» -> «Все одно виконати».
- **macOS:** правий клік на `Ambient.app` -> «Відкрити» -> «Відкрити».
  Якщо система пише, що програма пошкоджена: правий клік на розпаковану папку ->
  «Служби» -> «Новий термінал у папці», вставте команду і натисніть Enter:

      xattr -cr Ambient.app && open Ambient.app

- **Linux:** розпакуйте архів, у папці виконайте `chmod +x ambient && ./ambient`.
  Потрібна бібліотека ALSA (`libasound2` у Debian/Ubuntu, `alsa-lib` у Fedora).

## Збірка з вихідного коду

Встановіть Rust з <https://rustup.rs>, потім:

    cargo build --release

Готовий файл з'явиться в `target/release/`.

- **Windows:** потрібні Visual Studio Build Tools (робоче навантаження C++).
- **Linux (Fedora):** `sudo dnf install cargo gcc pkgconf-pkg-config alsa-lib-devel`, потім
  `bash install.sh` (`bash install.sh uninstall` для видалення).
- **Linux (Debian/Ubuntu):** `sudo apt install build-essential pkg-config libasound2-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev`.

## Клавіші

Пробіл пауза/відтворення - 1/2/3 світи - M панель мікшера - Вгору/Вниз гучність - R запис
T наступний тембр - X здивуй мене - L полегшена/повна графіка
Правий клік по кулі: зіграти ноту (висота залежить від позиції миші по X)

## Панель мікшера

- звук: еквалайзер (перетягуйте точки, подвійний клік скидає), реверберація, дилей, темп
- музика: тембр (м'який/дзвін/пад), щільність, блукання мелодії, регістр,
  зсув тональності, еволюція (повільні хвилі), дрейф тональності, «здивуй мене»

## Офлайн-рендер (без вікна, приблизно в 30 разів швидше за реальний час)

    ambient render --secs 3600 --world night --seed 42 --out night.wav

Однаковий seed дає однаковий твір. Використовуються збережені налаштування, якщо не вказано `--defaults`.

## Діагностика продуктивності

    AMBIENT_FPS=1 ambient      # виводить назву рендерера та середній час кадру
    AMBIENT_LITE=1 ambient     # примусово полегшена графіка (AMBIENT_LITE=0 примусово повна)

Полегшений режим також вмикається автоматично на програмному GL або коли кадри повільні.

## Файли

Записи зберігаються як 24-бітні WAV-файли:

| Система | Записи | Налаштування |
|---|---|---|
| Windows | `Music\Ambient` | `%APPDATA%\ambient` |
| macOS | `~/Music/Ambient` | `~/Library/Application Support/ambient` |
| Linux | `~/Music/Ambient` | `~/.config/ambient/state.json` |
