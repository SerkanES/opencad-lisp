;;; ===========================================================================
;;; PICKAREA.LSP  -  Area by clicking inside a closed region
;;; Requires the OpenCAD LISP plugin 1.1 or later (oc-highlight, bpoly).
;;; ---------------------------------------------------------------------------
;;; Click inside any closed area - lines, arcs, circles, ellipses, polylines
;;; (with arc segments), rectangles, splines, or any mix of them that meet or
;;; cross - and the area of the region around the click is calculated, the way
;;; HATCH finds its boundary. Islands inside the region are subtracted.
;;;
;;; Commands
;;;   PICKAREA  Click inside areas one after another. The measured boundary is
;;;             highlighted; each area, its perimeter and the running
;;;             total are printed. Enter ends the command, prints the total and
;;;             copies it to the clipboard.
;;;   PASET     Settings: area multiplier (unit conversion), decimals, unit
;;;             suffix, area text at the pick point, keep boundary polylines.
;;;
;;; Notes
;;;   * Objects on frozen or switched-off layers are not used as boundaries.
;;;   * Ends must really meet (no gap tolerance), as for a hatch with gap 0.
;;;   * Turn object snap off (F3) if a click near a line snaps onto it.
;;; ===========================================================================

(if (not *pa-scale*)  (setq *pa-scale*  1.0))   ; area multiplier, e.g. 0.000001 for mm2 -> m2
(if (not *pa-dec*)    (setq *pa-dec*    2))     ; decimal places
(if (not *pa-suffix*) (setq *pa-suffix* ""))    ; text after the number, e.g. " m2"
(if (not *pa-label*)  (setq *pa-label*  "No"))  ; "Yes" = write area text at the pick point
(if (not *pa-txth*)   (setq *pa-txth*   2.5))   ; area text height
(if (not *pa-keep*)   (setq *pa-keep*   "No"))  ; "Yes" = draw the boundary polylines

(defun pa:fmt (a) (rtos (* a *pa-scale*) 2 *pa-dec*))

(defun c:PICKAREA ()
  (if oc-highlight
    (pa:run)
    (alert "PICKAREA needs the OpenCAD LISP plugin 1.1 or later."))
  (princ))

(defun pa:run (/ pt res a total n)
  (setq total 0.0 n 0)
  (princ "\nPICKAREA - click inside closed areas, Enter to finish.")
  (while (setq pt (getpoint "\nPick interior point <Enter to finish>: "))
    ;; highlight the boundary that is measured; it stays lit until the next pick
    (if (setq res (oc-highlight pt))
      (progn
        (setq a (car res) total (+ total a) n (1+ n))
        (princ (strcat "\n  Area " (itoa n) ": " (pa:fmt a) *pa-suffix*
                       "   Perimeter: " (rtos (cadr res) 2 *pa-dec*)
                       "   Total: " (pa:fmt total) *pa-suffix*))
        (if (= *pa-keep* "Yes") (bpoly pt))
        (if (= *pa-label* "Yes")
          (entmake (list '(0 . "TEXT") (cons 10 pt) (cons 40 *pa-txth*)
                         (cons 1 (strcat (pa:fmt a) *pa-suffix*))
                         '(72 . 1) '(73 . 2) (cons 11 pt)))))
      (princ "\n  No closed area found around that point.")))
  (redraw)
  (if (> n 0)
    (progn
      (set_clipboard (pa:fmt total))
      (princ (strcat "\nTOTAL AREA (" (itoa n) " picked) = " (pa:fmt total) *pa-suffix*
                     "   (copied to clipboard)"))))
  (princ))

(defun pa:yesno (msg cur / k)
  (initget "Yes No")
  (setq k (getkword (strcat msg " [Yes/No] <" cur ">: ")))
  (if k k cur))

(defun c:PASET (/ v)
  (setq v (getreal (strcat "\nArea multiplier (1 = drawing units, 0.000001 = mm2 to m2) <"
                           (rtos *pa-scale* 2 8) ">: ")))
  (if v (setq *pa-scale* v))
  (setq v (getint (strcat "\nDecimal places <" (itoa *pa-dec*) ">: ")))
  (if v (setq *pa-dec* v))
  (setq v (getstring T (strcat "\nUnit suffix, . for none <" *pa-suffix* ">: ")))
  (cond ((= v ".") (setq *pa-suffix* ""))
        ((and v (/= v "")) (setq *pa-suffix* (strcat " " v))))
  (setq *pa-label* (pa:yesno "\nWrite area text at pick point?" *pa-label*))
  (if (= *pa-label* "Yes")
    (progn
      (setq v (getreal (strcat "\nText height <" (rtos *pa-txth* 2 2) ">: ")))
      (if v (setq *pa-txth* v))))
  (setq *pa-keep* (pa:yesno "\nDraw boundary polylines?" *pa-keep*))
  (princ "\nPICKAREA settings saved for this session.")
  (princ))

(princ "\nPICKAREA loaded. Type PICKAREA to pick areas, PASET for settings.")
(princ)
