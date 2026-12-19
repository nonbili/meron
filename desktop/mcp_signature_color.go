package meron

import (
	"math"
	"regexp"
	"strconv"
	"strings"
)

// The color names a signature may use, as NAMED_COLORS in
// frontend/src/lib/color.ts: the composer judges a color's contrast before it
// keeps it, so a name it cannot judge is not accepted.
var mcpSignatureNamedColors = map[string]string{
	"white":        "#ffffff",
	"whitesmoke":   "#f5f5f5",
	"ivory":        "#fffff0",
	"snow":         "#fffafa",
	"beige":        "#f5f5dc",
	"linen":        "#faf0e6",
	"azure":        "#f0ffff",
	"lavender":     "#e6e6fa",
	"wheat":        "#f5deb3",
	"gold":         "#ffd700",
	"yellow":       "#ffff00",
	"lightyellow":  "#ffffe0",
	"aqua":         "#00ffff",
	"cyan":         "#00ffff",
	"lime":         "#00ff00",
	"lightblue":    "#add8e6",
	"lightgreen":   "#90ee90",
	"lightgray":    "#d3d3d3",
	"lightgrey":    "#d3d3d3",
	"pink":         "#ffc0cb",
	"orange":       "#ffa500",
	"silver":       "#c0c0c0",
	"tan":          "#d2b48c",
	"gray":         "#808080",
	"grey":         "#808080",
	"darkgray":     "#a9a9a9",
	"darkgrey":     "#a9a9a9",
	"black":        "#000000",
	"navy":         "#000080",
	"midnightblue": "#191970",
	"darkblue":     "#00008b",
	"darkred":      "#8b0000",
	"darkgreen":    "#006400",
	"maroon":       "#800000",
	"purple":       "#800080",
	"teal":         "#008080",
	"olive":        "#808000",
	"red":          "#ff0000",
	"blue":         "#0000ff",
	"green":        "#008000",
	"magenta":      "#ff00ff",
	"fuchsia":      "#ff00ff",
}

var (
	mcpSignatureStyleAttr = regexp.MustCompile(`style="([^"]*)"`)
	mcpSignatureColorDecl = regexp.MustCompile(`(?i)(?:^|;) *color: *([^;]+)`)
	mcpSignatureRGB       = regexp.MustCompile(`(?i)^rgb\( *([0-9]{1,3}) *, *([0-9]{1,3}) *, *([0-9]{1,3}) *\)$`)
)

// mcpSignatureColorKept mirrors the composer's textStyleOf: a color it keeps is
// a known name, hex or rgb(), with at least 3:1 contrast on white, where a
// recipient most likely reads the mail. Others it drops, which would silently
// change a signature MCP reported saved.
func mcpSignatureColorKept(value string) bool {
	value = strings.ToLower(strings.TrimSpace(value))
	if named, ok := mcpSignatureNamedColors[value]; ok {
		value = named
	}
	var rgb [3]float64
	if m := mcpSignatureRGB.FindStringSubmatch(value); m != nil {
		for i := range rgb {
			n, _ := strconv.Atoi(m[i+1])
			rgb[i] = math.Min(255, float64(n))
		}
	} else if strings.HasPrefix(value, "#") && (len(value) == 4 || len(value) == 7) {
		hex := value[1:]
		if len(hex) == 3 {
			hex = string([]byte{hex[0], hex[0], hex[1], hex[1], hex[2], hex[2]})
		}
		for i := range rgb {
			n, err := strconv.ParseUint(hex[i*2:i*2+2], 16, 8)
			if err != nil {
				return false
			}
			rgb[i] = float64(n)
		}
	} else {
		return false
	}
	channel := func(v float64) float64 {
		v /= 255
		if v <= 0.04045 {
			return v / 12.92
		}
		return math.Pow((v+0.055)/1.055, 2.4)
	}
	l := 0.2126*channel(rgb[0]) + 0.7152*channel(rgb[1]) + 0.0722*channel(rgb[2])
	return 1.05/(l+0.05) >= 3
}

// mcpSignatureColorsKept reports whether every color in the signature's span
// styles is one the composer keeps.
func mcpSignatureColorsKept(html string) bool {
	for _, attr := range mcpSignatureStyleAttr.FindAllStringSubmatch(html, -1) {
		for _, decl := range mcpSignatureColorDecl.FindAllStringSubmatch(attr[1], -1) {
			if !mcpSignatureColorKept(decl[1]) {
				return false
			}
		}
	}
	return true
}
