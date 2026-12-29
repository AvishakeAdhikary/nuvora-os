**Not yet tested on a real board.** See [Status](https://github.com/AvishakeAdhikary/nuvora-os/blob/main/docs/STATUS.md).

**New**

- **AI on another machine.** Speech recognition, voices, own wake words and object detection can each run on this server, on another NuvoraOS, or at a provider. The dashboard says what is sent and whether it leaves your house. If the other machine fails, this server can take over.
- **Your own containers.** Paste a `docker run` command, a Compose file or the name of an image, look at what was understood, and install it. No Docker is needed.
- **Home Assistant and the agent.** The agent now also uses the prompts and documents Home Assistant offers. You see its tools and can switch off each one.
- **Four more languages:** German, Korean, Ukrainian and Simplified Chinese.

**Better**

- The dashboard stays quick while something else writes to a slow card.
- Several rare mistakes that needed two things in the same instant are gone.

**Good to know**

- Own containers get no devices and no administrator rights. Images that need them do not work.
- Translations have not been checked by native speakers.

To install on a card, write the `.img.xz` file. A running server finds the `.update` file by itself on its Updates page.
