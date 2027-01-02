---
title: Paint on a shape layer
description: Why painting tools can't change the pixels of a shape layer in PhotoCraft, and two ways to paint on your shape anyway.
order: 80
---

A shape layer keeps its outline and its fill editable, so painting tools can't change its pixels directly. Paint on a new layer above it, or rasterize it.

The Brush, the Eraser and most other painting tools ask whether to rasterize the shape first; **Learn More** in that question opens this page.

## Paint on a new layer above it

1. Click the shape layer in the **Layers** panel.
2. Choose **Layer › New › Layer…** and confirm. The new layer sits directly above the shape layer.
3. Paint on the new layer. The shape below stays editable.

To keep the paint inside the shape, choose **Layer › Create Clipping Mask** with the new layer selected.

To hide parts of the shape without losing it, add a layer mask to the shape layer and paint on the mask with black.

## Rasterize it

Choose **Layer › Rasterize › Shape**, or click **OK** in the question. The layer becomes a normal pixel layer that every tool can paint on, but you can no longer edit it as a shape.
