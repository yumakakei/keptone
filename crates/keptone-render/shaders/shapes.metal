// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

// The programs of shapes.hlsl in Metal's language, for macOS, which compiles them as the
// first editor opens (docs/DESIGN.md §8.3): one that sets each shape's bounds on the
// target, and three that give its pixels their light. The formulas are the same, and the
// tests hold both against those of src/cover.rs in binary64.

#include <metal_stdlib>
using namespace metal;

struct Shape {
    float4 bounds;
    uint4 place;
    float2 form;
    uint kind;
    uint first;
    float4 fill;
    uint4 rest;
};

struct Pixel {
    float4 at [[position]];
    uint4 place [[flat]];
    // The form's two numbers, the kind and the first word.
    uint4 form [[flat]];
    float4 fill [[flat]];
    uint4 rest [[flat]];
};

vertex Pixel corners(
    uint corner [[vertex_id]],
    uint instance [[instance_id]],
    // What takes a place in pixels to the target's: two factors, and two terms after them.
    constant float4 &map [[buffer(0)]],
    device const Shape *shapes [[buffer(1)]]
) {
    Shape shape = shapes[instance];
    float2 at = float2((corner & 1) != 0 ? shape.bounds.z : shape.bounds.x, (corner & 2) != 0 ? shape.bounds.w : shape.bounds.y);
    Pixel pixel;
    pixel.at = float4(at * map.xy + map.zw, 0.0, 1.0);
    pixel.place = shape.place;
    pixel.form = uint4(as_type<uint2>(shape.form), shape.kind, shape.first);
    pixel.fill = shape.fill;
    pixel.rest = shape.rest;
    return pixel;
}

fragment float4 solid(Pixel pixel [[stage_in]]) {
    return pixel.fill;
}

struct Given {
    float4 light [[color(0), index(0)]];
    float4 hidden [[color(0), index(1)]];
};

fragment Given mask(Pixel pixel [[stage_in]], device const uint *masks [[buffer(0)]]) {
    uint2 at = uint2(pixel.at.xy - as_type<float2>(pixel.place.xy));
    uint word = masks[pixel.form.w + at.y * uint(as_type<float>(pixel.form.x)) + at.x];
    float3 cover = float3(uint3(word, word >> 10, word >> 20) & 1023) / 1023.0;
    Given given;
    given.light = float4(pixel.fill.rgb * cover, pixel.fill.a * cover.g);
    given.hidden = float4(pixel.fill.a * cover, pixel.fill.a * cover.g);
    return given;
}

static float mean(float from, float to) {
    float low = saturate(from), high = saturate(to), run = to - from;
    if (run == 0.0) {
        return low;
    }
    return ((high - low) * 0.5 * (low + high) + (max(to, 1.0) - max(from, 1.0))) / run;
}

static float side(float depth, float2 normal) {
    float2 n = abs(normal);
    float most = max(n.x, n.y), least = min(n.x, n.y);
    return mean(0.5 + (depth - 0.5 * least) / most, 0.5 + (depth + 0.5 * least) / most);
}

struct Arc {
    float square;
    float near;
    float whole;
    float end;
};

static float edge(float square, float height) {
    return sqrt(max(square - height * height, 0.0));
}

static float below(Arc arc, float height) {
    float from = min(height, arc.whole), to = min(height, arc.end);
    float middle = 0.5 * (from + to), reach = 0.5 * (to - from);
    float a = 0.5384693101 * reach, b = 0.9061798459 * reach;
    float mean = 0.2844444444 * edge(arc.square, middle)
        + 0.2393143352 * (edge(arc.square, middle - a) + edge(arc.square, middle + a))
        + 0.1184634425 * (edge(arc.square, middle - b) + edge(arc.square, middle + b));
    return from + (to - from) * (mean - arc.near);
}

static float corner(float2 away, float radius, float2 straight) {
    if (away.y >= away.x) {
        away = away.yx;
        straight = straight.yx;
    }
    float near = away.x - 0.5, low = away.y - 0.5, high = away.y + 0.5;
    float beside = min(saturate(radius - near), straight.x + 2.0 * radius);
    if (high <= 0.0) {
        return beside;
    }
    Arc arc;
    arc.square = radius * radius;
    arc.near = near;
    arc.whole = near + 1.0 < radius ? edge(arc.square, near + 1.0) : 0.0;
    arc.end = near > 0.0 ? edge(arc.square, near) : radius;
    float rest = low >= 0.0 ? -below(arc, low) : beside * min(-low, straight.y) + below(arc, max(-low - straight.y, 0.0));
    return below(arc, high) + rest;
}

static float box(float2 away, float2 reach, float radius) {
    return corner(away - reach + radius, radius, 2.0 * (reach - radius));
}

static float begun(float beyond, bool end, float2 along) {
    if (end) {
        return side(beyond, along);
    }
    return beyond >= 0.0 ? 1.0 : 0.0;
}

static float column(Pixel pixel) {
    float2 way = as_type<float2>(pixel.form.xy) - float2(pixel.at.y - 0.5, 0.0);
    uint words[9] = {
        pixel.place.x, pixel.place.y, pixel.place.z, pixel.place.w, pixel.rest.x, pixel.rest.y, pixel.rest.z, pixel.rest.w, pixel.form.w
    };
    float cover = 0.0;
    float2 last = 0.0;
    for (int n = 0; n < 9; n++) {
        float2 next = way.x + way.y * (float2(words[n] & 0xffff, words[n] >> 16) / 65535.0);
        if (n > 0) {
            cover += max(mean(last.y, next.y) - mean(last.x, next.x), 0.0);
        }
        last = next;
    }
    return 0.125 * cover;
}

static float along(Pixel pixel) {
    float2 middle = pixel.at.xy, form = as_type<float2>(pixel.form.xy);
    float4 place = as_type<float4>(pixel.place), ways = as_type<float4>(pixel.rest);
    float ends = begun(dot(ways.xy, middle) - form.x, (pixel.form.z & 256) != 0, ways.xy)
        * (1.0 - begun(dot(ways.zw, middle) - form.y, (pixel.form.z & 512) != 0, ways.zw));
    if (ends <= 0.0) {
        return 0.0;
    }
    float2 from = middle - place.xy;
    if ((pixel.form.z & 255) == 4) {
        float2 normal = float2(-ways.y, ways.x);
        float away = dot(normal, from);
        return ends * (side(place.w - away, normal) - side(-place.w - away, normal));
    }
    float cover = corner(abs(from), place.z + place.w, 0.0);
    if (place.z > place.w) {
        cover -= corner(abs(from), place.z - place.w, 0.0);
    }
    return ends * cover;
}

fragment float4 formula(Pixel pixel [[stage_in]]) {
    uint kind = pixel.form.z & 255;
    if (kind == 2) {
        float4 place = as_type<float4>(pixel.place);
        float2 form = as_type<float2>(pixel.form.xy), away = abs(pixel.at.xy - place.xy);
        float outer = box(away, place.zw, form.x), inner = outer;
        if (form.y > 0.0) {
            inner = box(away, place.zw - form.y, max(form.x - form.y, 0.0));
        }
        return pixel.fill * inner + as_type<float4>(pixel.rest) * (outer - inner);
    }
    if (kind == 3) {
        return pixel.fill * column(pixel);
    }
    return pixel.fill * along(pixel);
}
