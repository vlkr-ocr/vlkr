/** @type {import('tailwindcss').Config} */
export default {
  content: ['./src/**/*.{html,js,svelte,ts}'],
  theme: {
    extend: {
      fontFamily: {
        sans: ['Inter', 'system-ui', 'sans-serif'],
        mono: ['JetBrains Mono', 'Fira Code', 'monospace'],
      },
      colors: {
        brand: {
          primary: 'var(--brand-primary)',
        },
        surface: {
          DEFAULT: '#181c27',
          2: '#1e2335',
        },
        border: {
          DEFAULT: '#2a3050',
          strong: '#3a4570',
        },
      },
    },
  },
  plugins: [],
};
