# Your group's server

Friends in StarScreen meet on a small server that one of you runs. It passes on what you share and keeps shared places until they run out. Everything is encrypted before it leaves your PC, so the server can't read any of it.

This guide sets it up on a Raspberry Pi with Tailscale Funnel. That's free, your friends need nothing but your invite, and nobody sees your home's address on the internet. Any 64-bit Linux works the same way.

You need:

- A Raspberry Pi 3, 4 or 5 with a **64-bit** system. `uname -m` should answer `aarch64`.
- A free [Tailscale](https://tailscale.com) account. Only the Pi needs Tailscale.

## 1. Put the server on the Pi

On the Pi, in a terminal:

```sh
mkdir -p ~/starscreen-friends && cd ~/starscreen-friends
curl -fLO https://github.com/jade-on-mesh/StarScreen/releases/latest/download/starscreen-friends-linux-arm64
curl -fLO https://raw.githubusercontent.com/jade-on-mesh/StarScreen/main/friends/install-pi.sh
sh install-pi.sh
```

It ends with **Running** and an address. The server now starts with the Pi and comes back by itself.

Check it: `curl http://localhost:7742` answers with a line about StarScreen.

## 2. Let your friends reach it

If Tailscale isn't on the Pi yet, install it from [tailscale.com/download](https://tailscale.com/download), then run `sudo tailscale up` and open the link it shows.

Then:

```sh
sudo tailscale funnel --bg 7742
```

The first time, it shows a link where you allow Funnel for your account. Allow it, and run the command again if it stopped.

It answers with an address like `https://mypi.tail1234.ts.net`. That's your group's server. It stays on when the Pi restarts.

> **Does the Pi use Funnel already?** See `tailscale funnel status`. If something else is there, give this one its own port: `sudo tailscale funnel --bg --https=8443 7742`. The address then ends in `:8443`.

**Test it from outside:** open the address on a phone with Wi-Fi off, and Tailscale off if the phone has it. You should see the same line about StarScreen. A new address can take ten minutes to work.

## 3. Start your group

1. In the StarScreen app, open **Options › Wing** and find **Friends**.
2. Type the name your friends will see.
3. Under **Start a group**, type the group's name and the server's address, and press **Start it**.
4. Press **Copy invite**, and send it to the people you want in the group.

They paste it under **Join a group**. The invite has the group's key in it: anyone who has it can join and read what's shared, so don't post it in public.

One server can hold many groups.

## Looking after it

| To | Run |
|---|---|
| See whether it's running | `systemctl status starscreen-friends` |
| See what it says | `journalctl -u starscreen-friends -n 50` |
| Update it | Step 1 again |
| Stop sharing it with the internet | `sudo tailscale funnel reset` (this clears every Funnel on the Pi) |
| Take it off the Pi | `sudo systemctl disable --now starscreen-friends` |

## When something's wrong

- **StarScreen says Not connected:** open the address in a browser on that PC. If it doesn't open, the trouble is between the PC and the Pi, not in StarScreen.
- **It works at home but not for friends:** Funnel isn't through yet. Wait ten minutes, then look at `tailscale funnel status`. It should say **Funnel on**. If it does and nobody outside gets in, update Tailscale on the Pi: version 1.102.1 had a fault that did this.
- **"This needs a 64-bit system":** the Pi has a 32-bit system. It needs the 64-bit Raspberry Pi OS.

## Other ways

- **Only at home, or friends on your Tailscale:** skip step 2, and use the address step 1 ended with.
- **Your own web address:** a Cloudflare Tunnel to `http://localhost:7742` works too.
- **A rented server:** the same script works on x86-64 Linux, with `starscreen-friends-linux-x86_64`. Put a web server with a certificate in front of it.
