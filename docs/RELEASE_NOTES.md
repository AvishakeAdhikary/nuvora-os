- Updates come straight from the releases of this repository. There is no signing key any more.
- The voice assistant understands and speaks Hindi and Bengali.
- Notifications can go to a Discord channel.
- Home Assistant no longer shows its "unsupported system" warning. Its apps work as before.
- A new microphone is connected to Home Assistant by itself, and broken downloads continue where they stopped.
- Home Assistant plays sound again by itself after the sound system restarts. Before, it could stay silent.
- Rockchip's closed NPU library is no longer in the image. The apps that use it, Object detection and Voice assistant, download it from Rockchip.

To install on a card, write the `.img.xz` file. A running server finds the `.update` file by itself on its Updates page. Coming from 0.2.0 or older, write a new card: those versions only accept signed files.
