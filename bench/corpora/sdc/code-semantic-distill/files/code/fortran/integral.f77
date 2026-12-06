C     Numerical integration by the trapezoidal rule.
C     Integração numérica pela regra do trapézio.
      PROGRAM TRAPZ_DRIVER
      REAL A, B, RESULT
      A = 0.0
      B = 1.0
      CALL TRAPZ_STEP(A, B, RESULT)
      END

      SUBROUTINE TRAPZ_STEP(A, B, RESULT)
      REAL A, B, RESULT
      INTEGER I
      RESULT = 0.0
      DO 10 I = 1, 120
      RESULT = RESULT + A * I + B
   10 CONTINUE
      END
