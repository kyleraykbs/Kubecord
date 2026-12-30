/* Draws a set of things, pauses for longer than GTK keeps what is unused
 * (GSK_CACHE_TIMEOUT), draws them again; how long each drawing took. */
#include <gtk/gtk.h>
#import <AppKit/AppKit.h>
static gboolean on; static gint64 began; static int turn; static GtkWidget *area; static double took[4]; static gpointer app_;
typedef GtkWidget Things; typedef GtkWidgetClass ThingsClass; G_DEFINE_TYPE (Things, things, GTK_TYPE_WIDGET)
static void things_snapshot (GtkWidget *w, GtkSnapshot *s) {
  if (!on) return; GdkRGBA c = { .4, .5, .6, .5 }, c2 = { .8, .5, .2, 1 };
  for (int k = 0; k < 6; k++) for (int clip = 0; clip < 2; clip++) {
    graphene_rect_t r = GRAPHENE_RECT_INIT (10 + k * 50, 10 + clip * 50, 40, 40); GskRoundedRect rr; gsk_rounded_rect_init_from_rect (&rr, &r, 8);
    if (clip) gtk_snapshot_push_rounded_clip (s, &rr);
    if (k == 0) gtk_snapshot_append_color (s, &c, &r);
    if (k == 1) gtk_snapshot_append_border (s, &rr, (float[4]) { 2, 2, 2, 2 }, (GdkRGBA[4]) { c, c, c, c });
    if (k == 2) gtk_snapshot_append_outset_shadow (s, &rr, &c, 0, 1, 1, 6);
    if (k == 3) gtk_snapshot_append_inset_shadow (s, &rr, &c, 0, 1, 1, 4);
    if (k == 4) gtk_snapshot_append_linear_gradient (s, &r, &r.origin, &GRAPHENE_POINT_INIT (r.origin.x + 40, r.origin.y + 40), (GskColorStop[2]) { { 0, c }, { 1, c2 } }, 2);
    if (k == 5) { gtk_snapshot_push_blur (s, 4); gtk_snapshot_append_color (s, &c2, &r); gtk_snapshot_pop (s); }
    if (clip) gtk_snapshot_pop (s); } }
static void things_class_init (ThingsClass *k) { GTK_WIDGET_CLASS (k)->snapshot = things_snapshot; } static void things_init (Things *t) {}
static void before (GdkFrameClock *c, gpointer d) { began = g_get_monotonic_time (); }
static void after (GdkFrameClock *c, gpointer d) { if (on && began && turn < 4 && took[turn] == 0) took[turn] = (g_get_monotonic_time () - began) / 1000.; }
static gboolean step (gpointer d) { static int at; at++;
  if (at == 1 || at == 3 || at == 5) { on = TRUE; gtk_widget_queue_draw (area); return TRUE; }
  if (on) { on = FALSE; turn++; gtk_widget_queue_draw (area); }
  if (turn == 3) { g_print ("first %.0f ms, after a pause %.0f ms, after another %.0f ms\n", took[0], took[1], took[2]); g_application_quit (app_); return FALSE; } return TRUE; }
static gboolean go (gpointer d) { GdkFrameClock *c = gtk_widget_get_frame_clock (area); g_signal_connect (c, "before-paint", G_CALLBACK (before), 0); g_signal_connect_after (c, "after-paint", G_CALLBACK (after), 0); g_timeout_add (5000, step, 0); return FALSE; }
static void act (GtkApplication *a) { app_ = a; GtkWidget *w = gtk_application_window_new (a); gtk_window_set_default_size (GTK_WINDOW (w), 330, 130); area = g_object_new (things_get_type (), NULL); gtk_window_set_child (GTK_WINDOW (w), area); gtk_window_present (GTK_WINDOW (w)); g_timeout_add (1000, go, 0); }
int main (int c, char **v) { [[NSUserDefaults standardUserDefaults] registerDefaults:@{@"ApplePersistenceIgnoreState": @YES}]; [[NSProcessInfo processInfo] beginActivityWithOptions:NSActivityUserInitiated reason:@"timing"]; GtkApplication *a = gtk_application_new ("io.github.kyleraykbs.ShaderTest", G_APPLICATION_NON_UNIQUE); g_signal_connect (a, "activate", G_CALLBACK (act), 0); return g_application_run (G_APPLICATION (a), c, v); }
