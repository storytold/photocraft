---
title: Paint on a Smart Object
description: Why painting tools and the Classic gradient can't change a Smart Object's pixels in PhotoCraft, and three ways to paint on one anyway.
order: 60
---

A Smart Object keeps its original contents, so painting tools can't change its pixels directly. Edit its contents, paint on a new layer above it, or rasterize it.

The Brush and most other painting tools ask whether to rasterize the Smart Object first. The Remove tool doesn't ask: it puts its fill on a new layer above the Smart Object. The Classic gradient shows "Could not use the gradient tool because the smart object is not directly editable." and changes nothing; **Learn More** in that message opens this page.

## Edit the contents

1. Click the Smart Object in the **Layers** panel.
2. Choose **Layer › Smart Objects › Edit Contents**. The contents open as a document of their own.
3. Paint or apply the gradient there.
4. Choose **File › Save**. The Smart Object updates with your changes, and stays a Smart Object.

## Paint on a new layer above it

1. Click the Smart Object in the **Layers** panel.
2. Choose **Layer › New › Layer…** and confirm. The new layer sits directly above the Smart Object.
3. Paint on the new layer.

To keep the paint inside the Smart Object's shape, choose **Layer › Create Clipping Mask** with the new layer selected.

## Rasterize it

Choose **Layer › Rasterize › Smart Object**. The layer becomes a normal pixel layer that every tool can paint on, but **Edit Contents** is no longer available for it.
