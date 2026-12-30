/* A card hangs on a button, as on Kubecord's server rail; leaving the button
 * takes the card away. The pointer goes button, card, window: posted to this
 * program alone, the real pointer stays where it is. */
#include <gtk/gtk.h>
#include <gdk/macos/gdkmacos.h>
#import <AppKit/AppKit.h>
static GtkWidget *win, *button, *card, *other; static int round_, left, entered;
static void gone (GtkEventController *c, gpointer d) { left++; if (card) { GtkWidget *w = card; card = NULL; gtk_popover_popdown (GTK_POPOVER (w)); gtk_widget_unparent (w); } }
static void came (GtkEventController *c, double x, double y, gpointer d) { entered++; }
static void move (GtkWidget *native, double x, double y) {
  NSWindow *w = gdk_macos_surface_get_native_window (GDK_MACOS_SURFACE (gtk_native_get_surface (GTK_NATIVE (native))));
  double h = [[w contentView] frame].size.height;
  [NSApp postEvent:[NSEvent mouseEventWithType:NSEventTypeMouseMoved location:NSMakePoint (x, h - y) modifierFlags:0 timestamp:[[NSProcessInfo processInfo] systemUptime] windowNumber:[w windowNumber] context:nil eventNumber:0 clickCount:0 pressure:0] atStart:NO]; }
static void over (GtkWidget *w, double *x, double *y) { graphene_rect_t r; if (!gtk_widget_compute_bounds (w, win, &r)) g_error ("no bounds"); *x = r.origin.x + r.size.width / 2; *y = r.origin.y + r.size.height / 2; }
static gboolean told (gpointer app) { g_print ("survived: %d rounds, entered %d, left %d, hover left behind: %d\n", round_, entered, left, !!(gtk_widget_get_state_flags (button) & GTK_STATE_FLAG_PRELIGHT)); g_application_quit (app); return FALSE; }
static gboolean step (gpointer app) {
  double x, y; static int at;
  switch (at++ % 4) {
  case 0: over (button, &x, &y); move (win, x, y); break;
  case 1: card = gtk_popover_new (); gtk_widget_set_can_target (card, FALSE); gtk_popover_set_autohide (GTK_POPOVER (card), FALSE); gtk_popover_set_child (GTK_POPOVER (card), gtk_label_new ("a card with some words")); gtk_widget_set_parent (card, button); gtk_popover_popup (GTK_POPOVER (card)); break;
  case 2: move (card, 30, 30); break;
  case 3: over (other, &x, &y); move (win, x, y); if (++round_ == 10) { g_timeout_add (400, told, app); return FALSE; } }
  return TRUE; }
static void act (GtkApplication *a) {
  win = gtk_application_window_new (a); gtk_window_set_default_size (GTK_WINDOW (win), 400, 300);
  GtkWidget *b = gtk_box_new (GTK_ORIENTATION_VERTICAL, 60); button = gtk_button_new_with_label ("server"); other = gtk_button_new_with_label ("other");
  gtk_box_append (GTK_BOX (b), button); gtk_box_append (GTK_BOX (b), other); gtk_window_set_child (GTK_WINDOW (win), b);
  GtkEventController *m = gtk_event_controller_motion_new (); g_signal_connect (m, "leave", G_CALLBACK (gone), NULL); g_signal_connect (m, "enter", G_CALLBACK (came), NULL); gtk_widget_add_controller (button, m);
  gtk_window_present (GTK_WINDOW (win)); g_timeout_add (120, step, a); }
int main (int c, char **v) { [[NSUserDefaults standardUserDefaults] registerDefaults:@{@"ApplePersistenceIgnoreState": @YES}]; GtkApplication *a = gtk_application_new ("io.github.kyleraykbs.CrossTest", G_APPLICATION_NON_UNIQUE); g_signal_connect (a, "activate", G_CALLBACK (act), NULL); return g_application_run (G_APPLICATION (a), c, v); }
