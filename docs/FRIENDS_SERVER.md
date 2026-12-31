# Your group's server

Friends in StarScreen meet on a small server that one of you runs. It passes on what you share and keeps shared places until they run out. Everything is encrypted before it leaves your PC, so the server can't read any of it.

Pick the machine it runs on:

| | Good for |
|---|---|
| **StarScreen on your own PC** | The quickest start. Friends can reach it while StarScreen is open. |
| **A Windows PC that's always on** | It starts with Windows and doesn't need StarScreen. |
| **A Raspberry Pi**, or any 64-bit Linux | Always on, for next to no power. |

Then let your friends reach it with Tailscale Funnel (step 2). That's free, your friends need nothing but your invite, and nobody sees your home's address on the internet. You need a free [Tailscale](https://tailscale.com) account, and only the machine with the server needs Tailscale.

## 1. Set the server up

### In StarScreen, on your own PC

In the app, open **Options › Wing › Friends › Run a server on this PC** and switch it on. It shows the address it has at home. If Windows asks about the firewall, allow private networks.

### On a Windows PC that's always on

1. Download [StarScreen-Friends-Server.exe](https://github.com/jade-on-mesh/StarScreen/releases/latest/download/StarScreen-Friends-Server.exe) on that PC and open it. Windows may warn that it doesn't know the program: **More info**, then **Run anyway**.
2. Type **1** to set it up, and allow it when Windows asks.

It says **Done** and shows its address at home. The server now starts with Windows, before anybody signs in. Set the PC not to go to sleep, as nobody can reach it then.

Choosing **2** instead only runs it until you close the window.

### On a Raspberry Pi

You need a Raspberry Pi 3, 4 or 5 with a **64-bit** system: `uname -m` should answer `aarch64`. On the Pi, in a terminal:

```sh
mkdir -p ~/starscreen-friends && cd ~/starscreen-friends
curl -fLO https://github.com/jade-on-mesh/StarScreen/releases/latest/download/starscreen-friends-linux-arm64
curl -fLO https://raw.githubusercontent.com/jade-on-mesh/StarScreen/main/friends/install-pi.sh
sh install-pi.sh
```

It ends with **Running** and an address. The server now starts with the Pi and comes back by itself.

Check it: `curl http://localhost:7742` answers with a line about StarScreen.

## 2. Let your friends reach it

Install Tailscale on the machine with the server, from [tailscale.com/download](https://tailscale.com/download).

**On Windows**, sign in to it, then run this in PowerShell:

```powershell
tailscale funnel --bg 7742
```

On a PC that's always on, also run `tailscale set --unattended=true`. Otherwise Tailscale waits for somebody to sign in after a restart.

**On a Pi or Linux**, run `sudo tailscale up` and open the link it shows, then:

```sh
sudo tailscale funnel --bg 7742
```

The first time, it shows a link where you allow Funnel for your account. Allow it, and run the command again if it stopped.

It answers with an address like `https://mypi.tail1234.ts.net`. That's your group's server. It stays on after a restart.

> **Does the machine use Funnel already?** See `tailscale funnel status`. If something else is there, give this one its own port: `tailscale funnel --bg --https=8443 7742`. The address then ends in `:8443`.

**Test it from outside:** open the address on a phone with Wi-Fi off, and Tailscale off if the phone has it. You should see the same line about StarScreen. A new address can take ten minutes to work.

## 3. Start your group

1. In the StarScreen app, open **Options › Wing** and find **Friends**.
2. Type the name your friends will see.
3. Under **Start a group**, type the group's name and the server's address, and press **Start it**.
4. Press **Copy invite**, and send it to the people you want in the group.

They paste it under **Join a group**. The invite has the group's key in it: anyone who has it can join and read what's shared, so don't post it in public.

One server can hold many groups.

## Looking after it

**On Windows:** open `StarScreen-Friends-Server.exe` again. It says whether the server is running, updates it to the version you opened, or takes it off the PC.

**On a Pi or Linux:**

| To | Run |
|---|---|
| See whether it's running | `systemctl status starscreen-friends` |
| See what it says | `journalctl -u starscreen-friends -n 50` |
| Update it | Step 1 again |
| Take it off the Pi | `sudo systemctl disable --now starscreen-friends` |

To stop sharing it with the internet, run `tailscale funnel reset` (with `sudo` on Linux). It clears every Funnel on that machine.

## When something's wrong

- **StarScreen says Not connected:** open the address in a browser on that PC. If it doesn't open, the trouble is on the way to the server, not in StarScreen.
- **It works at home but not for friends:** Funnel isn't through yet. Wait ten minutes, then look at `tailscale funnel status`. It should say **Funnel on**. If it does and nobody outside gets in, update Tailscale on that machine: version 1.102.1 had a fault that did this.
- **It stops working after the Windows PC restarts:** run `tailscale set --unattended=true` there.
- **It comes and goes on Windows:** the PC goes to sleep, or StarScreen was closed if the server runs in it.
- **"A friends server is running on this PC already":** use either the one in StarScreen or the one that starts with Windows, not both.
- **"This needs a 64-bit system":** the Pi has a 32-bit system. It needs the 64-bit Raspberry Pi OS.

## Other ways

- **Only at home, or friends on your Tailscale:** skip step 2, and use the address step 1 ended with.
- **Your own web address:** a Cloudflare Tunnel to `http://localhost:7742` works too.
- **A rented server:** the same script works on x86-64 Linux, with `starscreen-friends-linux-x86_64`. Put a web server with a certificate in front of it.
