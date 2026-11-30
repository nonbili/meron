import { useMemo } from 'react'
import { encode } from 'uqr'

export function QrCode({ value, size = 192, label }: { value: string; size?: number; label: string }) {
  const qr = useMemo(() => {
    const encoded = encode(value, { ecc: 'M', border: 2 })
    const segments: string[] = []
    for (let y = 0; y < encoded.size; y++) {
      const row = encoded.data[y]
      for (let x = 0; x < encoded.size; x++) {
        if (row[x]) segments.push(`M${x},${y}h1v1h-1z`)
      }
    }
    return { size: encoded.size, path: segments.join('') }
  }, [value])

  return (
    <div className="inline-flex rounded-2xl border border-border/60 bg-white p-3 shadow-sm">
      <svg
        role="img"
        aria-label={label}
        width={size}
        height={size}
        viewBox={`0 0 ${qr.size} ${qr.size}`}
        shapeRendering="crispEdges"
      >
        <rect width={qr.size} height={qr.size} fill="#ffffff" />
        <path d={qr.path} fill="#000000" />
      </svg>
    </div>
  )
}
