**Not yet tested on a real board.** The NPU parts were checked in Rockchip's simulator and with a stand-in, never on a real NPU. See [Status](https://github.com/AvishakeAdhikary/nuvora-os/blob/main/docs/STATUS.md).

**New**

- **Your own wake words.** Type up to eight on the Home automation page, in English, Hindi or Bengali. They will not be heard every time, so use "Teach my voice" for each word. The built-in wake word can be turned off.
- **An optional agent** for voice and chat, off by default. It works with the local model or any service that has the OpenAI or Anthropic protocol. It can use Home Assistant, search the web, read pages, use other tool servers (MCP) and follow commands you write yourself. While it is off, Home Assistant's own assistant answers as before. One switch changes between them.
- **Private web search**, a new app. It gives the agent a search engine without a key.
- **More work for the NPU:** voices, Hindi and Bengali speech recognition, and your own wake words now have models for it.
- **Performance page.** Choose for each job whether the NPU, GPU, video engine or processor does it, and see what is really used and why. It also has clock speeds and kernel values.
- **Advanced settings for every app:** memory and processor limits, priority, environment variables, and an editor for its configuration files.
- **Language models on the GPU**, as an experiment you have to choose. The processor takes over if the model fails its test there.
- **A logo**, a start animation for the dashboard and a start screen on HDMI.
- **A preview of the dashboard** with sample data, without a server: `preview.cmd`.

**Fixed**

- The Chinese voice could not start in 0.2.2.
- Choosing another built-in wake word had no effect once the voice assistant had run.

**Good to know**

- Language models cannot run on this board's NPU. Rockchip's software for them does not support the RK3566.
- The Voice assistant app needs 3.1 GB. Update it on the Applications page to get the new features.
- The Bengali voices changed. Both now come from one model that is understood better.

To install on a card, write the `.img.xz` file. A running server finds the `.update` file by itself on its Updates page. Coming from 0.2.0 or older, write a new card: those versions only accept signed files.
