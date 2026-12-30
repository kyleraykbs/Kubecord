/* How many fonts there are after the same ones were asked for many times. */
#include <pango/pangocairo.h>
#include <stdio.h>
int main (void) {
  PangoFontMap *map = pango_cairo_font_map_new ();
  const char *names[] = {"Segoe UI 12", "Tahoma 12", "Tahoma Bold 11"};
  int bad = 0;
  for (int aa = 0; aa < 4; aa++) for (int hint = 0; hint < 5; hint += 2) for (int m = 0; m < 3; m++) for (int n = 0; n < 3; n++) {
    PangoContext *context = pango_font_map_create_context (map);
    cairo_font_options_t *o = cairo_font_options_create ();
    cairo_font_options_set_antialias (o, aa); cairo_font_options_set_hint_style (o, hint); cairo_font_options_set_hint_metrics (o, m);
    pango_cairo_context_set_font_options (context, o);
    PangoFontDescription *desc = pango_font_description_from_string (names[n]);
    GHashTable *seen = g_hash_table_new_full (NULL, NULL, g_object_unref, NULL);
    gint64 begin = g_get_monotonic_time ();
    for (int i = 0; i < 1000; i++) {
      PangoFont *font = pango_font_map_load_font (map, context, desc);
      cairo_scaled_font_t *sf = pango_cairo_font_get_scaled_font (PANGO_CAIRO_FONT (font)); (void) sf;
      g_hash_table_add (seen, font);
    }
    double us = (g_get_monotonic_time () - begin) / 1000.0;
    guint count = g_hash_table_size (seen);
    if (count > 1) { bad++; printf ("%s aa=%d hint=%d metrics=%d: %u fonts for one, %.2f us each\n", names[n], aa, hint, m, count, us); }
    else if (n == 0 && aa == 0 && m == 0) printf ("%s aa=%d hint=%d: 1 font, %.2f us each\n", names[n], aa, hint, us);
    g_hash_table_unref (seen); g_object_unref (context); cairo_font_options_destroy (o); pango_font_description_free (desc);
  }
  /* Many sizes at once, as a page of text on several screens has. */
  PangoContext *context = pango_font_map_create_context (map);
  for (int many = 30; many <= 3000; many *= 10) {
    PangoFont **kept = g_new (PangoFont *, many); gint64 begin = 0;
    for (int round = 0; round < 3; round++) {
      if (round == 1) begin = g_get_monotonic_time ();
      for (int i = 0; i < many; i++) {
        PangoFontDescription *d = pango_font_description_from_string ("Tahoma");
        pango_font_description_set_absolute_size (d, (10 + i / 100.0) * PANGO_SCALE);
        PangoFont *f = pango_font_map_load_font (map, context, d);
        if (round == 0) kept[i] = f; else { if (f != kept[i]) bad++; g_object_unref (f); }
        pango_font_description_free (d);
      }
    }
    printf ("%d fonts: %.2f us to find one\n", many, (g_get_monotonic_time () - begin) / (2.0 * many));
    for (int i = 0; i < many; i++) g_object_unref (kept[i]);
    g_free (kept);
  }
  g_object_unref (context); g_object_unref (map);
  printf ("%s, %d wrong\n", bad ? "FAIL" : "PASS", bad); return bad != 0;
}
