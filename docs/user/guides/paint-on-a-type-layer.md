---
title: Paint on a type layer
description: Why painting tools can't change the pixels of a type layer in PhotoCraft, and two ways to paint on your text anyway.
order: 70
---

A type layer keeps its text editable, so painting tools can't change its pixels directly. Paint on a new layer above it, or rasterize it.

The Brush, the Eraser and most other painting tools ask whether to rasterize the type first; **Learn More** in that question opens this page. The Remove tool does nothing on a type layer. The Classic gradient shows "Could not use the gradient tool because the pixels in a type layer cannot be edited without first rasterizing the layer." and changes nothing.

## Paint on a new layer above it

1. Click the type layer in the **Layers** panel.
2. Choose **Layer › New › Layer…** and confirm. The new layer sits directly above the type layer.
3. Paint on the new layer. The text below stays editable.

To keep the paint inside the letters, choose **Layer › Create Clipping Mask** with the new layer selected.

To hide parts of the text without losing it, add a layer mask to the type layer and paint on the mask with black.

## Rasterize it

Choose **Layer › Rasterize › Type**, or click **OK** in the question. The layer becomes a normal pixel layer that every tool can paint on, but you can no longer edit its text.
