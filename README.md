<div align="center">

# ● Dot

**Своя операционная система на Rust для Nothing Phone (3a): загружается в оперативную память, ничего не прошивает**

<img src="https://img.shields.io/badge/Rust-no__std-000?style=flat-square&logo=rust">
<img src="https://img.shields.io/badge/arch-AArch64-0A84FF?style=flat-square">
<img src="https://img.shields.io/badge/SoC-Snapdragon_7s_Gen_3-E41F26?style=flat-square&logo=qualcomm&logoColor=white">
<img src="https://img.shields.io/badge/display-120_Hz-8E44AD?style=flat-square">
<img src="https://img.shields.io/badge/boot-fastboot_boot_(RAM)-34C759?style=flat-square">

<br><br>
<img src="docs/lock.png" width="260" alt="Домашний экран">&nbsp;&nbsp;&nbsp;
<img src="docs/home.png" width="260" alt="Виджеты">

</div>

> **In English.** Dot is my own operating system written in Rust (no_std, AArch64) for the Nothing Phone (3a).
> It boots straight into RAM with `fastboot boot`, so the phone's Android stays untouched. It has its own kernel
> with processes, a compositor with a frosted-glass UI and 120 Hz page flips, haptics, and a set of phone apps.
> A live-update tool swaps the running system without a reboot. Built together with Claude Code.


## ✨ Что внутри
- **Своё ядро:** вытесняющий планировщик, процессы в пользовательском режиме (EL0) с отдельным адресным пространством, обмен сообщениями как Mach ports, права для каждого процесса.
- **Свой графический сервер:** слои, анимации на пружинах, эффект «жидкого стекла», экран блокировки, пункт управления, переключатель приложений, 120 Гц без разрывов, виброотклик.
- **Приложения:** Настройки, Калькулятор, Таймер, Секундомер, Рисование, Змейка, Кирпичи, Задачи (потоки и нагрузка на CPU), Журнал.
- **Разработка без перезагрузок:** `tools/live.sh` обновляет приложения на работающем телефоне примерно за 0,4 секунды, `tools/reload.sh` меняет ядро прямо на ходу.
- **Безопасно для телефона:** загрузка через `fastboot boot`, разделы не трогаются.

> Сделано в паре с ИИ (Claude Code): архитектура, отладка на реальном железе, итерации по скриншотам.

## 🧭 Подробно

A minimal bare-metal OS in Rust for the Nothing Phone (3a) (SM7635), booted from
RAM with `fastboot boot`. Nothing is ever flashed.

## Kernel (since v0.3)

- `src/gic.rs`: GICv3 (Gunyah vGIC): own redistributor + EL1 virtual timer
  (INTID 27) as a 1 kHz tick; SPIs untouched.
- `src/sched.rs`: threads (64 KiB stacks), preemptive round-robin (10 ms slice),
  `sleep_ms`/`yield_now` via `svc`, CPU accounting. Threads: idle (`wfi`), usb,
  ui, shell. Subsystems run inside `arch::critical` (IRQs masked).
- `src/kexec.rs` + `tools/reload.sh`: **hot reload** - the new kernel goes over
  USB into the running Dot, which stops USB, turns the MMU off and jumps to it.
  ~10 s per iteration, the phone never reboots.

Shell: `ps`, `spin MS` (preemption test), `key home|up|down|ok|back`.
Phone app «Задачи» shows threads and CPU load.

## Architecture, after iOS (v0.5)

| iOS | Dot |
|---|---|
| XNU: processes | `src/proc.rs`: every job at EL0 in its own address space; a crash ends only that job |
| Mach ports | 128-byte messages, one queue per job, sender stamped by the kernel (`src/proto.rs`) |
| launchd | `user/src/main.rs`: starts jobs, restarts the ones that must live |
| backboardd + Core Animation | `src/bb.rs`: framebuffer, touch routing, layers, springs, lock screen, control centre, app switcher |
| SpringBoard, apps | `src/ui/`: one process each, draws only its own window |
| Sandbox, entitlements | rights per job in `proto::JOBS`, checked on every system call |
| APFS | `src/fs.rs`: private files + settings, RAM only: survives live update and hot reload, NOT a restart |
| fast cores | the kernel moves itself to cpu7 (A720), `src/cpu.rs` scales its clock; one core, no GPU |

    tools/live.sh       # new apps/home/display server on the running phone, about 0.4 s
    tools/reload.sh     # new kernel on the running phone, no fastboot
    tools/cmd.py "open 1" | "home" | "fault 1" | "fault b"    # start app, go home, crash tests

Only touch the EPSS registers listed in `src/cpu.rs`: reading the block as a whole
coincided with a sudden reset of the phone.

## Smooth motion, glass, vibration (v0.6)

- `src/display.rs`: three pictures in the display's own memory; a frame is drawn out of sight
  and shown at the panel's next refresh (120 Hz). At boot the kernel proves with the display
  engine's checksum that all three really reach the panel, otherwise it stays with one.
- Apps draw into a private draft first, and a window opens only once it has a picture.
- `src/rows.rs`: vector code for the compositor; the vector unit belongs to backboardd alone.
- `gfx::liquid`: Liquid Glass. The bezel refracts what lies below, with a colour fringe.
- `src/haptic.rs`: RT6010 motor over bit-banged I2C. `buzz 0..3` in the shell.
- Home screen: Телефон, Safari, Сообщения, Камера, Настройки, App Store, Фото. The older apps are
  added in App Store. Modem, Wi-Fi and camera have no drivers, those apps say so.
- `tools/bench.sh`: frame times and missed frames on the phone.

## Design rules (Apple HIG, read 23.12.2026)

3 px = 1 pt. Body 17 pt, nothing under 11 pt, no light weights; tap targets 44 pt (28 at
least); text contrast 4.5:1, bold and large 3:1 (`gfx::ink_on`); system colours with light
and dark variants (`ui::SYSTEM`); every button has a pressed state; destructive actions are
red, never the filled primary button; motion can be reduced in Настройки. Missing: text
size setting (Dynamic Type), automatic light/dark, VoiceOver.

## Touch and true-colour UI (v0.4)

- `src/touch.rs`: FocalTech FT3683G, bit-banged SPI on GPIO 0-3 (no DMA, no SMMU), own
  thread, up to 10 fingers. `src/rpmh.rs` votes its two rails on (3.3 V, 1.8 V).
- `src/ui/`: 1080x2392, 24-bit, antialiased (Inter, OFL), damage-based redraw into a
  cached back buffer; `src/screen.rs` copies the changed part and slides between screens.
  `src/ui` has no hardware in it and also runs in `sim/`.
- Up from the bottom edge = home, right from the left edge = back. Power = home, held = back.
- Assets: `tools/mkui.py` writes `src/ui/fonts.bin` and `src/ui/icons.bin`.

    tools/tour.sh OUTDIR                      # every screen in the PC simulator, checks damage
    tools/shot.py "tap 170 1300"              # act, then screenshot from the phone
    tools/cmd.py touch                        # controller and drawing statistics

Touch facts (pins, frame format, rails) come from UniXNU-asteroids (BSD-2-Clause-Patent).

## Unattended bring-up

    tools/auto.sh [variants]     # phone in Android with adb; tries DOT_USB_PWR 1, 2

Builds with `DOT_AUTORESET=1` reboot themselves (PSCI) when no USB host shows
up in 30 s or after a crash, so the phone returns to Android on its own.
`DOT_USB_PWR` (src/usb/power.rs): 0 = don't touch GCC, 1 = USB30_PRIM GDSC +
clocks (default), 2 = also pulse the controller block reset.

## What it did in v0.1

- boots from ABL as an arm64 `Image` (position independent, relocates itself), EL1 under Gunyah
- identity MMU: MMIO as Device, own image as WB, the framebuffer as non-cacheable, nothing else
- text console on ABL's splash framebuffer (JetBrains Mono 16x32, Latin + Cyrillic)
- **USB console**: a polled DWC3 device driver + CDC-ACM, so the phone shows up as
  `/dev/ttyACM*`. The full boot log is buffered (256 KiB) until the PC opens the port.
- shell: `help info usb peek dt clear crash reboot off`
- exceptions print ESR/ELR/FAR/registers and keep the USB console alive

## Workflow (no photos)

One-time setup (access to the port, keeps ModemManager away):

    sudo cp tools/70-dot.rules /etc/udev/rules.d/ && sudo udevadm control --reload

Then:

    tools/run.sh                 # build, RAM-boot, print the boot log received over USB
    tools/cmd.py info            # run a shell command on the phone, print the output
    tail -f logs/console.log     # everything ever received
    picocom /dev/ttyACM0         # interactive (stop tools/consoled.py first)

`tools/consoled.py` (started by run.sh) writes `logs/boot-*.log` per connection,
`logs/latest.log` points at the newest. Crash offsets: `tools/addr2sym.sh 0x...`.

## Layout

    src/main.rs     entry (_head, arm64 Image header, relocation), main loop
    src/arch.rs     MMU, caches, timer, exception vectors, PSCI
    src/board.rs    phone constants (framebuffer, USB base)
    src/fb.rs       framebuffer text console
    src/log.rs      kprintln!, log ring for USB
    src/usb/        DWC3 device driver + CDC-ACM descriptors
    src/shell.rs    command line
    src/dtb.rs      read-only DTB lookups
    tools/          build, boot, console daemon, font generator

Build needs only Fedora's rustc + ld.lld + mkbootimg; the matching
`aarch64-unknown-none-softfloat` core library lives in `toolchain/sysroot`
(unpacked from Fedora's rust-std-static RPM of the same rustc version).

## Storage and boot modes

- DotFS (`src/dotfs.rs`) lives in the first 256 MiB of `userdata`; nothing else on the
  flash is ever written. Android's data there is gone once it is formatted (`disk format yes`).
  `disk`, `disk check`, `disk erase yes`. Test: `rustc --edition 2021 --test src/dotfs.rs -o /tmp/t && /tmp/t`.
- Recovery (Vol+ at start, or `recovery`) and diagnostics (Vol-, or `diag`) are kernel
  menus that need no user programs.
- Installed: `tools/flash.sh` puts Dot into `boot_a` (backup of the original in
  `~/Projects/dot-backup`). `tools/update.sh` installs a newer system over USB that stays;
  `tools/reload.sh` / `tools/live.sh` only try one out. Settings has a factory reset.

## Programs and SDK

- `sdk/`: implement `App`, name it in `dot_app!`; `apps/counter` is an example. `tools/app.sh apps/NAME` builds,
  signs and installs over USB (four places, up to 1 MiB each; kept on the flash).
- ABI 1 = call and message numbers in `src/proto.rs`; they are never reused.
- Rights are listed in the package, the App Store asks before the first start, the kernel enforces them.
  Without "background" a program sleeps while it is not on screen.
- Systems (`tools/update.sh`) and programs need an Ed25519 signature by `~/.config/dot/sign.key`
  (keep a copy: without it the phone accepts nothing). `tools/reload.sh` and `live.sh` stay unsigned, for development.

## Reset, recovery, start without a PC

- `tools/flash.sh` (fastboot) and `tools/restore.sh` (USB, also in recovery) mark the system as new: it starts with
  everything erased and the first-start assistant. `KEEP=1 tools/flash.sh` and `tools/update.sh` leave the data.
- A reset removes settings, files and programs, overwrites their blocks with zeros and restarts. The system stays.
- Recovery: hold Vol+ at start, `recovery` in the shell, or five crashes of the interface in a row.
- A start without a PC leaves its log on the flash: `disk log`.
- Battery percent is drawn but unknown: the gauge is in the ADSP firmware. `pmic SID PERIPH` reads PMIC registers.
