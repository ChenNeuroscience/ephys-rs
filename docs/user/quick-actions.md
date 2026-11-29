# Quick actions

A quick action is a change to the setup that you can make again and again in one click: building a whole rig from
nothing, swapping one camera for another, switching between synthetic data and real devices, or opening the windows
you like to work with. They're offered in [basic mode](basic-mode.md), each as a button on the home pane, and each can
be undone (Ctrl/⌘ Z) in one step.

Quick actions are files. You can make your own from a setup you've built, change them in an editor, and share them
with the rest of your lab by copying the files. For most labs, a set of quick actions is all the customising
ephys-rs needs: see [do you need a build of your own?](#do-you-need-a-build-of-your-own).

## Using them

Basic mode lists the quick actions that would change the setup as it is now. One that's already been done isn't
offered again until something changes, and one that needs something the setup doesn't have (Chen-neuro's "Use VR
computer" needs a camera to swap out, say) isn't offered at all.

![The basic view, with the quick actions that still apply below the viewers](../../tests/snapshots/basic_after_quick_actions.png)

A quick action only adds and adjusts: it never removes a node or disconnects anything. What it no longer wants, it
disables, which keeps the node's settings for when it's wanted again. So doing one and then another (say "Use VR
computer", then "Use camera") switches back and forth without losing anything.

## Getting and managing them

ephys-rs comes with no quick actions of its own. The release's zip has the Chen lab's, in its "Quick actions" folder:
import them, or any someone has sent you, from **Settings › Quick actions › Import…**, which copies the files into
the app's quick actions folder.

![Settings › Quick actions](../../tests/snapshots/settings_quick_actions.png)

Settings › Quick actions lists them all:

- The tick beside each says whether it's offered in basic mode (restart ephys-rs to see the change).
- The pencil opens it in [the editor](#the-editor), and the bin deletes its file. Under its description is when it
  was last changed.
- **New…** makes a new one from the setup that's open (see [making one](#making-one)).
- The folder icon opens the folder the files are in, to copy them, back them up, or tidy them.

## How a quick action works

A quick action is a small graph of its own: the nodes and connections it's about. When it's done, each of its nodes is
looked for in the setup that's open, and what happens depends on whether it's found:

- **Found:** it can be enabled or disabled, and given some of the quick action's settings.
- **Not found:** it can be created, left out, or (if the quick action makes no sense without it) the quick action not
  offered at all.
- **Its window:** closed if it's open, or opened if it isn't.

Each connection between them is then made, or enabled or disabled if it's there already. A quick action can also choose
a [base directory](main-window.md#where-recordings-go) mode, and close or open the home pane.

Because nodes are found by what they are (and, if you like, what they're called), not by which setup they came from, a
quick action works on any setup that has the right nodes: yours, a colleague's, or one from last year.

## Making one

The easiest way to make a quick action is to build what you want by hand, then capture it:

1. Set the graph up as you want it to end up, in [advanced mode](graph.md), and open the windows you want open.
2. To capture only part of it, select those nodes.
3. In **Settings › Quick actions**, click **New…**. The editor opens with the graph (or the nodes selected) in it.
4. Give it a name and a description, check what it does with each node and connection (below), and **Save**.

What's captured to start with is "make the setup look like this": each node is created if it isn't found, each
connection is made if it can be, and each window that's open is opened. Nodes that are disabled in the graph are
disabled if found (and if their window's closed, it's closed). Nothing's done to nodes that are found already, so
the quick action won't overwrite settings you've adjusted since, unless you tell it to.

## The editor

![The quick action editor](../../tests/snapshots/quick_action_editor.png)

The editor shows the quick action's graph on a canvas, as advanced mode does, with a note under each node saying what
will happen to it. Click a node or a connection to change what's done with it, in the panel on the right. With nothing
selected, the panel shows the quick action itself.

You can't add nodes on the canvas, but you can delete them, with the bin at the top of the panel or Delete or
Backspace (a node's connections go with it). To add something, add it to the open graph and use
[Add to quick action](#compared-with-the-open-graph). **Help**, at the top right, opens this page.

### A node

![A node selected in the editor](../../tests/snapshots/quick_action_editor_node.png)

**Find a node that matches.** A node is found by its type, and by a label pattern, which is `.*` (any label) unless
you change it. Use the pattern to tell nodes of the same type apart: `(?i)low|lfp` matches a Band-pass Filter
labelled "Band-pass Low" or "LFP filter", for example, and not "Band-pass High". The ⓘ beside it has a cheat sheet.
Each node in the setup is used for one of the quick action's nodes at most, and if several could be, those with
only one candidate are paired first, then the rest left to right.

**If a matching node is found:**

- *Enabled/disabled*: do nothing, enable it, or disable it.
- *Settings*: do nothing, or apply some of the quick action's settings, ticking which. Chen-neuro's "Use synthetic
  data" applies just the board's and camera's *source*, so all their other settings are left as you have them.

**Else, if no matching node is found:** do nothing (the quick action is still offered, and leaves out this node's
connections and window), create the node (with all its settings as the quick action has them), or don't offer the
quick action.

**The node's window:** if it's open, do nothing or close it; if it isn't, do nothing or open it. A window that has
been open before always reopens where it was. The first time, it goes in one of three places:

- *Specific location*: exactly where it was when the quick action was made, in a group of the same size and
  position. This is how to make a quick action that lays windows out just so.
- *Use default location*: where ephys-rs puts any new window, building up its default layout.
- *By group shape*: as a tab in the largest, widest or tallest group, at the front or the back. Of two as wide, the
  widest is the shorter, and of two as tall, the tallest is the narrower.

Windows placed in a specific location go first, then those in the default location, then those by group shape; each
in turn left to right as they are in the editor. The ⓘ beside each choice shows a sketch of where the window goes.

![Choosing where a window opens](../../tests/snapshots/quick_action_editor_specific_location.png)

### A connection

![A connection selected in the editor](../../tests/snapshots/quick_action_editor_connection.png)

A connection's panel shows the two ends it joins, and what's done in each case:

- **If they're connected already:** do nothing, enable the connection, or disable it.
- **Else, if the input is free:** do nothing, or connect them (the default).
- **Else, if the input is occupied** (connected to something else): do nothing, or swap to this connection. This is
  how chen-neuro's "Use VR computer" makes the tracker view take its positions from the VR computer instead of the
  camera. Swapped connections are drawn in the warning colour on the canvas.

Either way, the source's other connections are left as they are.

### The quick action itself

With nothing selected, the panel has the quick action's name and description (shown on its button), and:

- **Compared with the open graph** (see below).
- **Home:** whether to close the home pane if it's open, or open it if it isn't. It always opens where it was.
- **Base directory:** do nothing, or apply a mode, such as "Subject, date and trial". Only the mode is chosen: its
  directory and anything else set for it stay as they are. It isn't changed while recording.

### Compared with the open graph

"The open graph" is the setup that's open in the app. The editor compares the quick action with it, in a line such as
"Not in the quick action: 19 nodes, 38 connections, 6 incompatible. Not in the open graph: 2 nodes, 8 connections." **Add to quick action** adds the
nodes and connections the open graph has and the quick action doesn't. A connection the quick action can't take, as
it would replace one of the quick action's own, is counted as incompatible and left out.

### Settings from the open graph

A few things a quick action keeps can't be typed into the editor, because they come from the graph: the settings it
applies (or creates a node with), where a window goes in a specific location, and the base directory mode. Beside each
is a mark:

- an **orange square**: as saved in the quick action (a new quick action has none);
- a **green dot**: as in the open graph now;
- both, one inside the other: the two are the same;
- a **dash**: neither.

Click the mark to adopt the open graph's setting. Hovering over a mark explains it.

![Settings to apply, with a mark beside each](../../tests/snapshots/quick_action_editor_settings.png)

So to change a value a quick action applies (a threshold, a window's position):

1. Do the quick action, then change the setup by hand until it's how you want it.
2. Open the quick action in the editor, and click the marks of what you changed, so they turn to green dots.
3. Save.

## Sharing them

Each quick action is a file named after it (`name.quick-action.json`), in the folder Settings › Quick actions opens. To
share one, send the file, and have your colleague use **Import…**. A quick action's text pasted into the app (where
settings can be pasted) opens it in the editor, ready to save, which is handy for sending one in a message.

Quick actions keep working as ephys-rs is updated: they're brought up to date as projects are. One that uses a node
type the app doesn't have (from another lab's build) can't be read, and Settings says so.

## Do you need a build of your own?

Probably not, to start with. The Chen lab's build has all the [standard components](README.md#contents), and with
your own quick actions you can set up your rigs, switch between ways of working, and lay out windows, all without
programming. Many labs can use it as it is.

A [build of your own](../../README.md#customising-for-your-lab) is for when you need something only code can give you: a
node for a device or a processing step of your own, or recordings named in a way of your own. It's not hard to make
one when you get there, and your quick actions come with you.
