# start: First steps
SysMon shows two things: what takes up your disk space, and how your computer is doing right now.

## The row at the top
- **Disk space** finds out which files and folders are big.
- **Hardware** shows processor, memory, disks, network and graphics card, live.
- **Processes** lists the running programs and can end them.
- **Handbook** is this book. Every page of the hardware tab has a small **?** that opens its chapter.

## Moving the window
![window]
Drag the free part of the top row to move the window. A double click there makes it as big as the screen and back. Pull at the edges to change its size.

## SysMon is careful
- It never deletes anything for good. It only moves things to the trash, and only after you agree.
- It works without the rights of an administrator. Linux asks for your password only when you install an update, raise a priority or change a service.
- A value that Linux does not tell is shown as **–**, never as an invented number.

# space: Disk space
Here you find out why a drive is full.

## Looking at a drive
1. Click a drive, or **Choose folder …**
2. Wait a moment until SysMon has looked at everything.
3. Click the biggest folder, again and again, until you see what takes up the space.

## The coloured picture
![treemap]
Every box is a file. The bigger the box, the bigger the file. The colour says what kind of file it is. Click a box to find the file in the list. Point at a box to see its path, its size and its share.

## Going around
- **Up** or the Backspace key goes back.
- The small arrow in front of a folder opens it inside the list.
- Click a colour at the bottom to see only videos, only pictures and so on. **All** shows everything again.

# clean: Making room
Three buttons help you to find what you no longer need.

- **Largest files** shows the 500 biggest files of the open folder, wherever they are in it.
- **Duplicates** finds files of 1 MB and more with the same content.
- **Large folders** lists folders that take up unusually much space, for example caches.

## Moving something to the trash
1. Right-click the file or folder.
2. Choose **Move to trash …**
3. Read the full path in the question, and agree only if it is the right one.

The space becomes free only after you empty the trash of your desktop. Until then you can get everything back from there.

## What is safe?
Your own videos, pictures and downloads are your decision. Files outside your home folder belong to the system: leave them alone if you are not sure.

# hardware: Reading the graphs
![graph]
The right edge is now, the left edge is one minute ago. Each corner of a line is the average of three seconds. Only the last one is the value of this moment.

- The numbers at the left edge say how much the upper edge and the middle stand for, those at the bottom how long ago it was.
- Move the mouse over a graph to see earlier values.
- A gap in a line means that nothing was measured then, for example while the computer was asleep.

## Overview
The first page shows all parts at a glance. Click a part at the left to see more about it.

# cpu: Processor (CPU)
The processor does the calculations of all programs.

- **Utilization** says how busy it is. A high value for a short time is normal. If it stays high while you do nothing, look at the list of programs below the graph.
- **System** is the part of the utilization that Linux itself needs, for example for disks and network. The rest are programs.
- **Speed** changes all the time. The processor slows down to save power when there is little to do.
- **Cores** can work side by side. **Logical processors** can be more, because many cores do two things at once.
- **Waiting** says how much of the time programs had to wait for a free core. If it is often high, the processor is too slow for what you do.

# memory: Memory (RAM)
The memory holds what the programs are working with right now. It is empty after switching off.

![memory]

- **Programs** is what your programs use. This is what counts.
- **Files** are copies that make reading faster. Linux gives this memory back at once when a program needs it, so it is not lost.
- **Free** is not used for anything. Little free memory is normal and good.
- **Available** is what programs can still get: the free part and most of the files.

## Is it enough?
Look at **Waiting**. If it is often above 0, or if **Swap traffic** is always busy, programs have to wait for memory. Close some of them, or buy more. **Memory modules** says what is plugged in, and **Most that fits** how much is possible.

## What is swap?
A place on the disk for things that no longer fit into the memory. It is much slower. Some swap in use is harmless, constant traffic is not.

# disk: Disks
- **Active time** says how much of the time the disk was busy. Near 100% everything that reads or writes has to wait.
- **Read** and **Write** say how much data is moving right now.
- **Answer time** says how long the disk needs for one job. An SSD often needs less than 1 ms, a hard disk about 10 ms. Much more means that it cannot keep up.
- **Accesses/s** says how many of these jobs it does per second.
- **Drives on this disk** shows how full it is. Leave some room: a full drive makes the system slow and stops updates.

The list of programs shows only your own, and what they do on all disks together. Linux tells no more to a normal user.

# network: Network
- **Receive** is what comes to your computer, for example a download. **Send** is what leaves it.
- **Speed of the cable** is the most that the connection to your router can do. Your internet is often slower.
- **IP address** is the number of your computer in your home network.
- **Lost packets** were broken or thrown away since the start. A little is normal. If it grows quickly while something is slow, look at the cable or the Wi-Fi signal.
- **Your programs that are connected to other computers** counts the open connections of each program. Many are normal for a browser.
- **Signal** is the strength of the Wi-Fi. It is always below 0: -50 dBm is very good, -75 dBm and less is weak.

The values are in bytes. Internet providers count in bits: 100 Mbit/s are about 12 MB/s.

# gpu: Graphics card (GPU)
The graphics card draws windows, videos and games.

- **Utilization** near 100% in a game is normal and good: the card does all that it can.
- **Video** is the part that plays and records videos.
- **Memory** holds pictures and textures. If it is full, games begin to stutter.

A second card in a laptop sleeps to save power. SysMon does not wake it up and says so.

The list of programs works with one card of AMD or Intel. The driver of NVIDIA does not tell what each program uses.

# heat: Temperatures and fans
![temperature]

Each part has its own limit, set by its maker. SysMon uses these limits: yellow means that a part is close to its limit or above the first one, red means that it is too hot.

- Processors and graphics cards may get quite warm in games. They slow down by themselves before they are damaged.
- Disks like it cooler than processors.

## If something is red
1. Look at the processor and graphics card pages: is a program working hard?
2. Check that nothing covers the openings for air, and that the fans turn.
3. Dust is the most common reason in older computers. Switch the computer off before you clean it.

**All sensors** shows every value with its lowest and highest. **Reset min/max** starts these anew, for example before a game.

# battery: Battery
- **Charge** is how full it is right now.
- The power says how fast it empties or fills. Fewer watts mean that it lasts longer.
- **Empty in about** counts with the power of this moment, so it jumps when you start or close something.
- **Health** says how much it still holds compared to when it was new. It gets less with the years.
- **Charge cycles** says how often it was filled as a whole. Many batteries hold about 80% after 500 to 1000.

A bright screen, games and videos need the most power.

# processes: Processes
A process is a running program. The apps from your menu come first, each with everything that belongs to it.

- Click a title such as **CPU** or **Memory** to sort.
- Type into **Search** to find a program.
- The small arrow shows the single processes of a program.
- **All**, **Apps** and **Background** choose which programs you see.
- Tick **Tree** to see which program has started which. A closed line stands for everything below it, also when you end or pause it.

## More about a program
Click a program. Beside the list you see graphs only for it, how long it has been running, its open files, its connections, and which package it comes from. This also helps when a file is said to be in use.

- **Pause** lets it stand still until you click **Continue**. Nothing is lost.
- **Lower priority** lets other programs go first when the processor is busy. How much this helps depends on your Linux; the saver mode always works. Linux asks for your password when you undo this.
- **Saver mode** allows it only a quarter of the processor cores, so that others get more. You can switch it off at any time.
- **Cores** lets you choose each core yourself.

All of this lasts until the program ends.

## The menu of the right mouse button
Right-click a program, here or in a list of the tab **Hardware**. The menu has everything from above, and also:

- **Show program file** opens the folder in which the program is.
- **Copy** copies its name, its number or its path, for example to ask for help.
- **Search with Google** opens your browser. Google gets the name of the program, nothing else.
- **Restart …** ends an app and opens it again, after a question. It helps when an app hangs. Save your work first.

Grey lines are not possible right now. For programs of the system, the reason is at the bottom.

## For experts
**Settings …**, **Expert** switches this on.

- **Right now** and **Threads** say what the program does or waits for. The name in brackets is the place inside Linux.
- **Loaded libraries** are files with program code that it uses. “Old version” means that an update has replaced the file, and the program uses the new one after you close and open it.
- **Save the memory …** writes everything the program has in its memory into a file, for a debugger. It can be big and contain passwords, so give it to nobody whom you do not trust. Zorin OS and Ubuntu usually ask for your password for this.

## Ending a program
1. Click the program, then **End program …**
2. Agree. The program is asked politely to stop.

What you have not saved in that program is lost. Programs of the system and those that your desktop needs cannot be ended here.

## Peaks
Names the programs that suddenly used much more processor, memory or disk in the last 5 minutes. Look here when the fan gets loud. SysMon watches only while its big window is open.

# login: Start and services
The tab **Processes** has a row at the top. Besides the programs it shows what starts by itself, the services and the users.

## At login
These programs start after you log in. Many of them make logging in slower.

- Take the tick away and a program no longer starts by itself. It stays installed, and you can start it from the menu.
- The change counts from the next login. Set the tick again to undo it.
- What the desktop itself needs has no tick.

## Services
A service works in the background, for example for printers or Bluetooth.

- **Ended with an error** comes first. **Start** tries it again.
- **Restart …** often helps when something hangs, for example the sound.
- **Stop …** lasts until you start it again or, for most, until the computer starts again.
- A few services cannot be started by hand. The question says so before you stop one.

A right click on a service or on a program **At login** opens a menu, also to search for its name.

If you do not know a service, leave it as it is. What the whole system needs cannot be changed here.

## Users
Everybody who is logged in, and what all their programs use together.

## Last days
Shows what each program has used today, in 7 days or in 30 days, also while SysMon was closed.

- **CPU time** is how long the processor worked for it. Four cores that work for one minute count as four minutes.
- **Disk** is what it has read and written together. Linux tells it only about your own programs.
- **Open for** is how long it was running, not how long you have used it.

Only the names and these sums are kept, only on your computer. **Settings …** switches it off and can delete it.

# warnings: Warnings
SysMon tells you with a message of your desktop when

- a part is too hot,
- less than 10% of a drive is free, or
- 90% of the memory is used.

Under **Settings …**, **Warnings** you can choose other limits. Your own limit for heat counts for the processor and the graphics card, instead of what their makers say. Below 80 °C it will often warn during games.

It does so also while its window is closed, and only if the problem lasts longer than 30 seconds. **Settings …** switches each kind or everything off, and shows a test message.

# recording: Recording values
- **Record** in the tab Hardware notes all values, one row for each measurement, at most one per second. **Stop and save …** makes a table of them, for example for LibreOffice.
- **Save the last days …** makes a table of the last 30 days, with one average for each minute.

Both stay on your computer. **Settings …** switches the last days off and can delete them.

## Values in a game
**Settings …**, **Windows and keys** can show a small display with load and temperature in a corner of the screen. It takes no clicks. If a game covers it, choose “borderless window” in the game.

# settings: Settings
**Settings …** at the top right has groups at the left side. Everything counts at once.

- **Look**: size of the text, °C or °F, and what SysMon shows first.
- **Measuring**: how often the values change, and how many minutes the graphs show.
- **Usual settings …** brings everything back as it was in the beginning. What is kept about the last days stays as you chose it.

## Which graphs you see
Each page in the tab Hardware has **Graphs …** at its top right. Take away the tick of what you do not need. The biggest graph of a part, for example of the processor, always stays.

## Holding the values
**Pause values** holds all numbers and graphs on the screen, so that you can look at them calmly. Warnings and a running recording go on. **Continue values** lets them move again.

# windows: Windows and keys
**Mini window** in the tab Hardware shows all loads in a small window. It stays on top of the others until you take away the tick at **On top**, and also when the big window is closed.

**Settings …**, **Windows and keys** has two more ways to SysMon. Both are off until you switch them on.

- **Icon beside the clock**: a click shows the most important values and opens SysMon or the mini window. Debian needs the package gnome-shell-extension-appindicator for this.
- **Ctrl+Shift+Esc opens SysMon**: works everywhere, also when SysMon is closed. Switch it off before you remove SysMon from the computer, else the keys stay in the list of your desktop.

## Keys in SysMon
- **Ctrl+Tab**: next tab. **Ctrl+Shift+Tab**: the one before.
- **Ctrl+F**: search in the programs, the services and the handbook, or type a folder.
- **Delete**: end the chosen program, or move the chosen file to the trash. SysMon asks first.
- **Backspace**: one folder up in the tab Disk space.

# updates: Updates
SysMon looks for a new version when it starts, and when you click **Check for updates**. It shows what is new, and installs only after you agree. Then Linux asks for your password.

SysMon sends nothing about you or your files.

## If something does not work
The version from the .tar.gz file does not update itself. Download the .deb file from the page of SysMon on GitHub and open it with a double click.
