// Makes a cartoon PNG much smaller: keeps its 256 most-used colours (no dithering, so flat areas
// stay flat and compress well) and saves it as a 256-colour PNG. Used by art/render.ps1.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Linq;
using System.Runtime.InteropServices;

public static class Shrink
{
    /// <summary>Rewrites the PNG at path with at most 256 colours. Returns the new size in bytes.</summary>
    public static long ToPalette(string path)
    {
        int width, height;
        int[] pixels;
        using (var original = new Bitmap(path))
        using (var source = new Bitmap(original.Width, original.Height, PixelFormat.Format32bppArgb))
        {
            using (Graphics g = Graphics.FromImage(source)) g.DrawImage(original, 0, 0, original.Width, original.Height);
            width = source.Width; height = source.Height;
            BitmapData data = source.LockBits(new Rectangle(0, 0, width, height), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            pixels = new int[width * height];
            Marshal.Copy(data.Scan0, pixels, 0, pixels.Length);
            source.UnlockBits(data);
        }

        // Most-used colours first; skip ones nearly the same as a colour already chosen, so the
        // palette also covers the softened edges between areas.
        var counts = new Dictionary<int, int>();
        foreach (int p in pixels) { int n; counts.TryGetValue(p, out n); counts[p] = n + 1; }
        var palette = new List<int>();
        foreach (int colour in counts.OrderByDescending(c => c.Value).Select(c => c.Key))
        {
            if (palette.Count == 256) break;
            if (counts.Count > 256 && palette.Any(c => Distance(c, colour) < 40)) continue;
            palette.Add(colour);
        }
        if (palette.Count < 256)   // room left: add the next most-used colours, near or not
            foreach (int colour in counts.OrderByDescending(c => c.Value).Select(c => c.Key))
            {
                if (palette.Count == 256) break;
                if (!palette.Contains(colour)) palette.Add(colour);
            }

        var nearest = new Dictionary<int, byte>();
        var indexes = new byte[width * height];
        for (int i = 0; i < pixels.Length; i++)
        {
            byte index;
            if (!nearest.TryGetValue(pixels[i], out index))
            {
                int best = 0, bestDistance = int.MaxValue;
                for (int k = 0; k < palette.Count; k++)
                {
                    int d = Distance(palette[k], pixels[i]);
                    if (d < bestDistance) { bestDistance = d; best = k; }
                }
                index = (byte)best;
                nearest[pixels[i]] = index;
            }
            indexes[i] = index;
        }

        using (var result = new Bitmap(width, height, PixelFormat.Format8bppIndexed))
        {
            ColorPalette colours = result.Palette;
            for (int k = 0; k < colours.Entries.Length; k++)
                colours.Entries[k] = k < palette.Count ? Color.FromArgb(palette[k]) : Color.Black;
            result.Palette = colours;
            BitmapData data = result.LockBits(new Rectangle(0, 0, width, height), ImageLockMode.WriteOnly, PixelFormat.Format8bppIndexed);
            for (int y = 0; y < height; y++) Marshal.Copy(indexes, y * width, data.Scan0 + y * data.Stride, width);
            result.UnlockBits(data);
            result.Save(path, ImageFormat.Png);
        }
        return new System.IO.FileInfo(path).Length;
    }

    // Squared distance between two colours, weighting green most as the eye does.
    static int Distance(int a, int b)
    {
        int dr = ((a >> 16) & 255) - ((b >> 16) & 255), dg = ((a >> 8) & 255) - ((b >> 8) & 255), db = (a & 255) - (b & 255);
        return 3 * dr * dr + 4 * dg * dg + 2 * db * db;
    }
}
