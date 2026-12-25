# iOS visual polish

## This pass

- The lock screen and home screen use an iOS-like unpadded hour (`9:41`, not `09:41`).
- Russian weekday names in the date line now start with a capital letter, matching the
  localized lock-screen date presentation.
- The large lock-screen/home clock now uses Inter Display Regular instead of SemiBold.
  This is a closer visual match to Apple's lighter clock typography while retaining
  the bundled, redistributable SIL Open Font License font.
- The compact status-bar time remains visible above the Dynamic Island on the lock screen.

## Font licensing

Dot currently bundles Inter / Inter Display under the SIL Open Font License. Apple's
SF Pro is proprietary and is not included or extracted from an Apple system image.
Inter Display Regular is used as the closest practical bundled alternative. If the
project owner has a separate license permitting SF Pro use and redistribution in this
OS, the font atlas generator can be adapted to those supplied font files.

## Deliberately not faked

The README documents that Dot currently has no modem, Wi-Fi, or camera drivers and
that its battery percentage is not available from the current hardware interface.
Those status indicators should only become live when their respective drivers
provide real values.

## Remaining visual differences

- Dot uses Inter / Inter Display, not Apple's proprietary SF Pro files.
- Home widgets and Control Centre controls expose Dot-specific functions and should
  not be replaced with nonfunctional iOS lookalikes.
- Matching iOS pixel-for-pixel would also require equivalent platform services,
  notification sources, connectivity hardware support, and application behavior.
