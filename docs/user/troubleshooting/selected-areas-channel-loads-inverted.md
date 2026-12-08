---
title: A saved alpha channel loads the opposite selection
description: Fix a Selected Areas alpha channel from PhotoCraft 0.24.2 or earlier that selects the opposite area when a PSD or TIFF is opened in a newer version.
order: 27
verified: 0.24.3
---

Deselect, click the affected channel in the **Channels** panel, choose **Image** ▸ **Adjustments** ▸ **Invert**, then save the file. The channel loads your original selection again. For a TIFF, follow the saving step below so you keep its transparency.

## Symptoms

- A PSD or TIFF has an alpha channel whose **Channel Options…** are set to **Selected Areas**.
- The channel was made in PhotoCraft 0.24.2 or earlier.
- In PhotoCraft 0.24.3 or later, **Select** ▸ **Load Selection…** selects everything except the area you saved.

## Fix

1. Open the file.
2. Choose **Select** ▸ **Deselect**. If something is still selected, **Invert** only changes that part of the channel. The command is greyed out when nothing is selected.
3. In the **Channels** panel, click the affected alpha channel.
4. Choose **Image** ▸ **Adjustments** ▸ **Invert**.
5. Save the file:
   - PSD: choose **File** ▸ **Save**.
   - TIFF: choose **File** ▸ **Save As…** and give the copy a new name. In **TIFF Options**, turn on **Save Transparency** if it is offered. It starts off for a file with alpha channels, and saving with it off fills transparent areas with white.

Do steps 3 and 4 once for each affected channel before you save. Inverting a channel a second time brings the problem back.

Changing the channel from **Selected Areas** to **Masked Areas** does not fix it: PhotoCraft inverts the channel at the same time, so it loads the same selection as before.

Leave a channel alone if it already loads the right selection.

## Why this happens

Since 0.24.3, a **Selected Areas** channel shows the selected area in black. Earlier versions stored it in white. PhotoCraft's own `.pcraft` files are converted when they open. PSD and TIFF files do not say which version saved the channel, so PhotoCraft cannot convert them for you. **Masked Areas** channels are not affected.

## Still stuck?

Report it in the [issue tracker](https://github.com/storytold/photocraft/issues) with your version from **Help** ▸ **System Info**.
